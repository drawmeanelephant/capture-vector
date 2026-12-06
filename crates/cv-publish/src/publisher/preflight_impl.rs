use super::*;

impl<'a> Publisher<'a> {
    // ── preflight ────────────────────────────────────────────────────

    /// Build the target profile into the run's own output dir, run
    /// validate/check/ruleset on those bytes, seal a grant (or record
    /// the blocks). Nothing is delivered.
    pub fn preflight(
        &mut self,
        req: &PreflightRequest,
        ruleset: &dyn Ruleset,
        ids: &mut dyn IdGen,
    ) -> Result<PreflightOutcome> {
        let cfg = &req.config;
        validate_destination(&cfg.adapter, &cfg.destination)?;
        let seed = ids.next();
        run_dir(&seed)?;
        let target = cfg.target.id().to_string();
        let publish = confined(&self.root, Path::new(".cv/publish"))?;
        std::fs::create_dir_all(&publish)?;
        // An IdGen can restart when the app restarts, and a crash before the
        // first journal append can leave an orphan run directory behind. Pick
        // the first durable-sequence id unused in both the journal and the
        // filesystem; existing directories are evidence and are never reused.
        let mut nonce = self.journal.records().len() as u64;
        let (run, _run_rel, dir) = loop {
            let candidate = StableId(format!("{}-{}", seed.0, nonce));
            let rel = run_dir(&candidate)?;
            let dir = confined(&self.root, Path::new(&rel))?;
            let occupied = match std::fs::symlink_metadata(&dir) {
                Ok(_) => true,
                Err(e) if e.kind() == ErrorKind::NotFound => false,
                Err(e) => return Err(e.into()),
            };
            if self.run(&candidate).is_none() && !occupied {
                std::fs::create_dir(&dir)?;
                break (candidate, rel, dir);
            }
            nonce = nonce
                .checked_add(1)
                .ok_or_else(|| PublishError::Refused("publish run id sequence exhausted".into()))?;
        };
        let site_rel = site_dir(&run)?;
        std::fs::create_dir(dir.join("site"))?;

        // The digest precedes even the read-only plan normalization: a
        // profile swapped while Boris is planning must not be hashed as if
        // it were the profile Boris normalized.
        let source_before = self.source_digest()?;
        let prepared = crate::profile_preflight::prepare_steps(&self.root, self.engine, cfg, &run)?;
        let normalized_plan = prepared.publication_plan.clone();
        let proof_target = prepared
            .proof_target
            .clone()
            .unwrap_or_else(|| DEFAULT_HTML_TARGET.into());
        let mut blocks = prepared.blocks;
        for (step, verb) in prepared.steps {
            match self.engine.run(&verb, Box::new(|_| {})) {
                Ok(ExitClass::Ok) => {}
                Ok(x) => {
                    let detail = if step == "proof-verify" {
                        proof_finding_detail(&dir.join("site"))
                    } else {
                        String::new()
                    };
                    let verdict = if step == "proof-verify" {
                        " — deploy blocked by Boris proof verify"
                    } else {
                        ""
                    };
                    blocks.push(format!("{step}: {x:?}{verdict}{detail}"));
                }
                Err(e) => blocks.push(format!("{step}: {e}")),
            }
            if self.source_digest()? != source_before {
                blocks.push("source inputs changed during preflight".into());
                break;
            }
            if step == "build" && !blocks.is_empty() {
                break;
            }
        }
        let (nostr_unsigned, nostr_seal) = self.seal_nostr_plan(
            cfg,
            &run,
            normalized_plan.as_ref(),
            &source_before,
            &mut blocks,
        )?;
        if self.source_digest()? != source_before
            && !blocks
                .iter()
                .any(|b| b == "source inputs changed during preflight")
        {
            blocks.push("source inputs changed during preflight".into());
        }
        let site = confined(&self.root, Path::new(&site_rel))?;
        let output_files = match inventory(&site) {
            Ok(files) => files,
            Err(e) => {
                blocks.push(format!("output inventory: {e}"));
                Vec::new()
            }
        };
        if blocks.is_empty() && output_files.is_empty() {
            blocks.push("build: output dir is empty".into());
        }
        let inv_bytes = std::fs::read(site.join("_boris/proof/artifacts.json")).ok();
        let (files, kinds, proof_inventory_valid) = match ingest::artifact_inventory(&site) {
            Ok(Some(idx)) => {
                let count = idx.artifacts.len();
                let (files, kinds, valid) = evaluate_proof_inventory(
                    &idx,
                    &proof_target,
                    &output_files,
                    &site,
                    &mut blocks,
                );
                // G5: one byte buffer feeds parse, binding and seal — the
                // descriptor is checked against the same bytes just parsed.
                if valid && let Some(bytes) = &inv_bytes {
                    evaluate_proof_checks(
                        &site,
                        bytes,
                        count,
                        &sha256(bytes).to_hex(),
                        &proof_target,
                        &mut blocks,
                    );
                }
                (files, kinds, valid)
            }
            Ok(None) => {
                blocks.push("proof artifacts: artifacts.json missing".into());
                Default::default()
            }
            Err(e) => {
                blocks.push(format!("proof artifacts: {e}"));
                Default::default()
            }
        };
        let graph = self.read_graph(&run)?;
        if blocks.is_empty() && graph.is_none() {
            blocks.push("graph: not produced".into());
        }
        if proof_inventory_valid && let Some(graph_bytes) = &graph {
            match graph_html_paths(graph_bytes) {
                Ok(expected) => {
                    let actual: std::collections::BTreeSet<String> = files
                        .iter()
                        .filter(|f| is_html_page(kinds.get(&f.path).map(String::as_str)))
                        .map(|f| f.path.clone())
                        .collect();
                    for path in expected.difference(&actual) {
                        blocks.push(format!("graph: {path} has no sealed HTML artifact"));
                    }
                    for path in actual.difference(&expected) {
                        blocks.push(format!(
                            "graph: sealed html-page artifact {path} has no IR page"
                        ));
                    }
                }
                Err(e) => blocks.push(e.to_string()),
            }
        }
        let mut advisory = Vec::new();
        if blocks.is_empty() {
            let verdict = ruleset.evaluate(&PreflightArtifacts {
                site: &site,
                files: &files,
                kinds: &kinds,
                ir_graph: Some(confined_file(&self.root, Path::new(&graph_file(&run)?))?.as_path()),
                config: cfg,
            });
            blocks.extend(
                verdict
                    .blocking
                    .into_iter()
                    .map(|b| format!("ruleset: {b}")),
            );
            advisory = verdict.advisory;
        }

        let proof = if proof_inventory_valid {
            match ingest::from_output_dir(&run, &site) {
                Ok(p) => p,
                Err(e) => {
                    blocks.push(format!("proof artifacts: {e}"));
                    Default::default()
                }
            }
        } else {
            Default::default()
        };
        for n in proof.artifacts {
            self.append(Entry::Artifact(n))?;
        }
        for n in proof.checks {
            self.append(Entry::Check(n))?;
        }
        for n in proof.claims {
            self.append(Entry::Claim(n))?;
        }
        if !advisory.is_empty() {
            self.append(Entry::Advisory {
                run: run.clone(),
                findings: advisory,
            })?;
        }

        if !blocks.is_empty() {
            self.append(Entry::PreflightBlocked {
                run: run.clone(),
                target,
                blocks: blocks.clone(),
            })?;
            return Ok(PreflightOutcome::Blocked { run, blocks });
        }

        let plan = SealedPlan {
            target: target.clone(),
            adapter: cfg.adapter.clone(),
            destination: cfg.destination.clone(),
            site: site_rel,
            proof_target: prepared.proof_target,
            files,
            nostr: nostr_seal,
        };
        let grant = PreflightGrant {
            artifact_set_hash: match artifact_seal_hash(
                &site,
                &plan.files,
                nostr_unsigned.as_deref(),
            ) {
                Ok(h) => h,
                Err(e) => {
                    let blocks = vec![format!("proof artifacts: unreadable for sealing: {e}")];
                    self.append(Entry::PreflightBlocked {
                        run: run.clone(),
                        target,
                        blocks: blocks.clone(),
                    })?;
                    return Ok(PreflightOutcome::Blocked { run, blocks });
                }
            },
            graph_hash: sha256(graph.as_deref().unwrap_or_default()),
            plan_hash: plan.hash()?,
            target_cfg_hash: target_cfg_seal_hash(&self.root, cfg, &run)?,
            ruleset_hash: ruleset.hash(),
            boris_version: self.engine.locate()?.version,
        };
        self.append(Entry::GrantIssued {
            run: run.clone(),
            target,
            grant: grant.clone(),
            plan: serde_json::to_value(&plan)?,
            target_cfg: serde_json::to_value(cfg)?,
        })?;
        self.events.push(PublishEvent::PreflightIssued {
            grant: Box::new(grant.clone()),
        });
        Ok(PreflightOutcome::Granted { run, grant })
    }

    /// Ask Boris for the native unsigned Nostr publication artifact and
    /// seal its exact bytes beside the run. Capture Vector validates the
    /// artifact envelope and its consistency with the normalized publication
    /// metadata, but never reimplements the article selection or signing
    /// semantics.
    fn seal_nostr_plan(
        &self,
        cfg: &TargetConfig,
        run: &StableId,
        normalized_plan: Option<&cv_contracts::publication_plan::PublicationPlan>,
        source_before: &Hash,
        blocks: &mut Vec<String>,
    ) -> Result<(Option<Vec<u8>>, Option<NostrArtifactSeal>)> {
        if cfg.target.id() != "nostr-nip23" {
            return Ok((None, None));
        }
        let declared_relays = normalized_plan
            .and_then(|plan| plan.nostr.as_ref())
            .filter(|nostr| nostr.enabled)
            .map(|nostr| nostr.relays.clone());
        let Some(declared_relays) = declared_relays else {
            blocks.push("nostr plan: normalized publication profile does not enable Nostr".into());
            return Ok((None, None));
        };
        let profile = cfg.profile.as_deref().unwrap_or("boris.json");
        let output = match self.engine.plan_nostr(profile, &CancelToken::new()) {
            Ok(output) if output.exit == ExitClass::Ok && !output.stdout.is_empty() => output,
            Ok(output) => {
                blocks.push(format!("nostr plan: {:?}", output.exit));
                return Ok((None, None));
            }
            Err(e) => {
                blocks.push(format!("nostr plan: {e}"));
                return Ok((None, None));
            }
        };
        let bytes = output.stdout.into_bytes();
        if self.source_digest()? != *source_before
            && !blocks
                .iter()
                .any(|b| b == "source inputs changed during preflight")
        {
            blocks.push("source inputs changed during preflight".into());
        }
        let artifact = match cv_contracts::nostr::decode_publication_plan(&bytes) {
            Ok(artifact) => artifact,
            Err(e) => {
                blocks.push(format!("nostr plan artifact: {e}"));
                return Ok((None, None));
            }
        };
        if artifact.articles.is_empty() {
            blocks.push("nostr plan: artifact selects no articles".into());
        }
        if artifact.delivery.relays.is_empty() {
            blocks.push("nostr plan: artifact selects no relays".into());
        }
        if artifact.delivery.relays != declared_relays {
            blocks
                .push("nostr plan: relay set differs from normalized publication metadata".into());
        }
        let rel = nostr_plan_file(run)?;
        let path = confined_file(&self.root, Path::new(&rel))?;
        std::fs::write(&path, &bytes)?;
        let seal = NostrArtifactSeal {
            plan_file: "nostr-plan.json".into(),
            plan_sha256: sha256(&bytes),
            bundle_file: "nostr-bundle.json".into(),
            report_file: "nostr-publish-report.json".into(),
            articles: artifact.articles.len() as u64,
            relays: artifact.delivery.relays.len() as u64,
            expected_pubkey: artifact.author.expected_pubkey.clone(),
        };
        Ok((Some(bytes), Some(seal)))
    }
}
