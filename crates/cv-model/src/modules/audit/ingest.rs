use super::*;
use crate::module::PageRecord;

fn compiler_subject(
    d: &Diagnostic,
    page_paths: &BTreeMap<String, usize>,
    pages: &[PageRecord],
) -> NounId {
    if let Some(span) = &d.span
        && let Some(page) = page_paths.get(&span.path).map(|&i| &pages[i])
    {
        return NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(noun_kind::PAGE),
            stable: StableId(page.id.clone()),
        };
    }
    let basis = d
        .span
        .as_ref()
        .map(|span| span.path.as_str())
        .unwrap_or("project");
    NounId {
        account: AccountId("local".into()),
        kind: NounKind::register(noun_kind::ARTIFACT),
        stable: StableId(format!(
            "compiler-diagnostic:{}",
            cv_rules::sha256(basis.as_bytes()).to_hex()
        )),
    }
}

fn compiler_finding(
    d: &Diagnostic,
    page_paths: &BTreeMap<String, usize>,
    pages: &[PageRecord],
) -> AuditFinding {
    let subject = compiler_subject(d, page_paths, pages);
    let identity = serde_json::to_vec(&(&d.code, &d.severity, &d.span, &d.message))
        .expect("diagnostic identity serializes");
    let severity = match d.severity {
        DiagnosticSeverity::Error => Severity::Error,
        DiagnosticSeverity::Warning => Severity::Warning,
        DiagnosticSeverity::Note => Severity::Info,
    };
    let build = d.build_version.as_ref().map(|b| b.0.clone());
    AuditFinding {
        pack: COMPILER_PACK.into(),
        finding: cv_core::rules::Finding {
            code: d.code.clone(),
            tier: AuthorityTier::EngineDocumented,
            severity,
            status: CheckStatus::Failed,
            key: DedupKey {
                code: d.code.clone(),
                subject: subject.clone(),
                target_hash: cv_rules::sha256(&identity),
            },
            subject,
            evidence: cv_core::rules::Evidence {
                summary: d.message.clone(),
                detail: Some(serde_json::json!({
                    "source": "compiler diagnostic",
                    "diagnostic": d,
                    "build_version": build,
                })),
            },
            fix: None,
            lifecycle: FindingLifecycle::Open,
        },
    }
}

fn compiler_entry(id: String, af: AuditFinding, state: FindingLifecycle, d: &Diagnostic) -> Entry {
    let mut entry = Entry::new(id, af, state);
    entry.diagnostic = Some(d.clone());
    entry
}
impl AuditModule {
    fn merge_diagnostics(&mut self, diagnostics: &[Diagnostic], successful_build: bool) {
        let mut seen = BTreeSet::new();
        let mut inserted = false;
        let mut changed = false;
        for d in diagnostics {
            let af = compiler_finding(d, &self.page_paths, &self.snap.pages);
            let id = key_id(&af.finding.key);
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(&i) = self.positions.get(&id) {
                let prior = self.entries[i].state;
                let state = if prior == FindingLifecycle::Fixed {
                    self.overrides
                        .get(&id)
                        .copied()
                        .unwrap_or(FindingLifecycle::Open)
                } else {
                    prior
                };
                if state != prior {
                    changed = true;
                    self.entries[i].state = state;
                }
                if self.entries[i].diagnostic.as_ref() != Some(d) {
                    self.entries[i] = compiler_entry(id, af, state, d);
                }
                continue;
            }
            let state = self
                .overrides
                .get(&id)
                .copied()
                .unwrap_or(FindingLifecycle::Open);
            self.entries.push(compiler_entry(id, af, state, d));
            inserted = true;
            changed = true;
        }
        if successful_build {
            let missing: Vec<String> = self
                .compiler_ids
                .iter()
                .filter(|id| !seen.contains(*id))
                .cloned()
                .collect();
            for id in missing {
                if let Some(&i) = self.positions.get(&id)
                    && self.entries[i].state != FindingLifecycle::Fixed
                {
                    self.entries[i].state = FindingLifecycle::Fixed;
                    changed = true;
                }
            }
        }
        if inserted {
            sort_entries(&mut self.entries);
        }
        if changed || !self.saved_filters.is_empty() {
            self.reindex();
        }
    }

    pub(super) fn entry_stale(&self, e: &Entry) -> bool {
        if e.state == FindingLifecycle::Fixed {
            return false;
        }
        if let Some(d) = &e.diagnostic {
            return match (&d.build_version, &self.current_build) {
                (Some(build), Some(current)) => build.0 != *current,
                (None, Some(_)) | (Some(_), None) => true,
                (None, None) => false,
            };
        }
        self.stale
    }

    pub(super) fn entry_attr_row(&self, e: &Entry) -> NounAttrRow {
        let noun = NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(if e.diagnostic.is_some() {
                noun_kind::DIAGNOSTIC
            } else {
                noun_kind::FINDING
            }),
            stable: StableId(e.id.clone()),
        };
        let f = &e.af.finding;
        let stale = self.entry_stale(e);
        let mut attrs = BTreeMap::new();
        let text = |attrs: &mut BTreeMap<String, AttrValue>, key: &str, value: String| {
            attrs.insert(key.into(), AttrValue::Text(value));
        };
        text(&mut attrs, "code", f.code.clone());
        text(&mut attrs, "pack", e.af.pack.clone());
        text(
            &mut attrs,
            "severity",
            e.diagnostic.as_ref().map_or_else(
                || severity_label(f.severity()).into(),
                |d| format!("{:?}", d.severity).to_lowercase(),
            ),
        );
        text(
            &mut attrs,
            "status",
            format!("{:?}", f.status).to_lowercase(),
        );
        text(
            &mut attrs,
            "lifecycle",
            if e.failed() {
                lifecycle_label(e.state).into()
            } else {
                "not checked".into()
            },
        );
        text(&mut attrs, "tier", tier_label(f.tier).into());
        text(&mut attrs, "subject", f.subject.stable.0.clone());
        text(&mut attrs, "subject_kind", f.subject.kind.as_str().into());
        text(&mut attrs, "summary", f.evidence.summary.clone());
        attrs.insert("blocking".into(), AttrValue::Bool(e.blocks_publish()));
        attrs.insert("stale".into(), AttrValue::Bool(stale));
        attrs.insert("fresh".into(), AttrValue::Bool(!stale));
        if let Some(d) = &e.diagnostic {
            text(&mut attrs, "message", d.message.clone());
            if let Some(build) = &d.build_version {
                text(&mut attrs, "build", build.0.clone());
            }
            if let Some(span) = &d.span {
                text(&mut attrs, "path", span.path.clone());
                attrs.insert("line".into(), AttrValue::Int(span.line as i64));
                attrs.insert("col".into(), AttrValue::Int(span.col as i64));
            }
        }
        NounAttrRow {
            noun,
            fields: attrs,
        }
    }

    /// Replace the Boris check findings with `report`'s; one that is gone
    /// from the newer report is fixed. `false` when `report` is not a
    /// check report (a usage error prints prose instead).
    fn merge_check(&mut self, report: &str) -> bool {
        let Ok(found) = boris_check::check_findings(report) else {
            return false;
        };
        let (mut prev, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == boris_check::PACK);
        for af in found {
            let id = key_id(&af.finding.key);
            let state = match prev.iter().position(|e| e.id == id) {
                Some(i) if prev[i].state != FindingLifecycle::Fixed => prev.remove(i).state,
                Some(i) => {
                    prev.remove(i);
                    self.overrides
                        .get(&id)
                        .copied()
                        .unwrap_or(FindingLifecycle::Open)
                }
                None => self
                    .overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(FindingLifecycle::Open),
            };
            next.push(Entry::new(id, af, state));
        }
        for mut e in prev {
            e.state = FindingLifecycle::Fixed;
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.reindex();
        true
    }
}

impl EventIngestPort for AuditModule {
    fn ingest(&mut self, env: &Envelope) -> bool {
        match &env.payload {
            AppEvent::Engine(EngineEvent::BuildFinished { diagnostics, .. }) => {
                self.current_build = env.build_id.as_ref().map(|build| build.0.clone());
                self.merge_diagnostics(diagnostics, true);
                self.evaluate();
                true
            }
            AppEvent::Engine(EngineEvent::BuildFailed { diagnostics, .. }) => {
                self.current_build = env.build_id.as_ref().map(|build| build.0.clone());
                self.merge_diagnostics(diagnostics, false);
                let was = self.stale;
                self.stale = self.hashes.is_some();
                if was != self.stale || !self.saved_filters.is_empty() {
                    self.reindex();
                }
                true
            }
            AppEvent::Engine(EngineEvent::VerbReported(r)) if r.verb == "check" => {
                self.merge_check(&r.stderr)
            }
            _ => false,
        }
    }
}

impl NounAttrProjectionPort for AuditModule {
    fn attr_rows(&self) -> Vec<NounAttrRow> {
        self.entries
            .iter()
            .map(|e| self.entry_attr_row(e))
            .collect()
    }
}
