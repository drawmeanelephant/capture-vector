//! Evidence-merge behavior for utility link audits and content audits.
//!
//! Rows merged here are advisory evidence; the merge only reconciles module
//! presentation and lifecycle state, never upstream report semantics.

use super::*;

fn link_audit_finding(run_id: &str, f: &LinkAuditEvidence) -> AuditFinding {
    let subject = NounId {
        account: AccountId("local".into()),
        kind: NounKind::register(noun_kind::ARTIFACT),
        stable: StableId(format!("link-audit:{}", f.source)),
    };
    let target = format!("{}:{}:{}", f.source, f.line, f.target);
    let code = format!("link_audit_{}", f.kind);
    AuditFinding {
        pack: LINK_AUDIT_PACK.into(),
        finding: cv_core::rules::Finding {
            code: code.clone(),
            tier: AuthorityTier::Heuristic,
            severity: Severity::Error,
            status: CheckStatus::Failed,
            key: DedupKey {
                code,
                subject: subject.clone(),
                target_hash: cv_rules::sha256(target.as_bytes()),
            },
            subject,
            evidence: cv_core::rules::Evidence {
                summary: format!(
                    "Migration-lab link audit found {} in {} at line {}: {}. Heuristic/advisory evidence only; it cannot block publish.",
                    f.kind, f.source, f.line, f.reason
                ),
                detail: Some(serde_json::json!({
                    "run_id": run_id,
                    "source": f.source,
                    "target": f.target,
                    "line": f.line,
                    "kind": f.kind,
                    "reason": f.reason,
                    "authority": "heuristic advisory; never blocks preflight or publish",
                })),
            },
            fix: Some(cv_core::rules::FixIt {
                description: "Review the rendered local link or fragment in the built output."
                    .into(),
                replacement: None,
            }),
            lifecycle: FindingLifecycle::Open,
        },
    }
}

impl AuditModule {
    /// Replace utility link-audit findings with the newest run's rows.
    /// They are constructed as Heuristic even at Error severity, so the
    /// authority boundary — never blocking — is structural rather than a
    /// severity convention.
    pub fn merge_link_audit(&mut self, run_id: &str, findings: &[LinkAuditEvidence]) {
        let (mut prev, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == LINK_AUDIT_PACK);
        for f in findings {
            let af = link_audit_finding(run_id, f);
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
    }

    pub fn merge_content_audit(&mut self, evidence: ContentAuditEvidence) {
        if let ContentAuditEvidence::GenericComplete(run) = evidence {
            let projection = project_source_audit(
                &AccountId("local".into()),
                &run.findings,
                run.baseline.as_ref(),
                SourceAuditEnforcement::AdvisoryOnly,
            );
            merge_source_audit(self, &projection);
            self.source_worklists = projection.worklists;
            return;
        }
        let ContentAuditEvidence::Complete(run) = evidence else {
            return;
        };
        let projection = content_audit::project_content_audit(&run);
        let (previous_pack, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == CONTENT_AUDIT_PACK);
        let mut previous_by_id: BTreeMap<String, Entry> = BTreeMap::new();
        for e in previous_pack {
            previous_by_id.entry(e.id.clone()).or_insert(e);
        }
        for mut af in projection.findings {
            let id = key_id(&af.finding.key);
            let state = match previous_by_id.remove(&id) {
                Some(prior) => {
                    preserve_content_audit_population(&mut af, &prior.af);
                    if prior.state != FindingLifecycle::Fixed {
                        prior.state
                    } else {
                        self.overrides
                            .get(&id)
                            .copied()
                            .unwrap_or(FindingLifecycle::Open)
                    }
                }
                None => self
                    .overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(FindingLifecycle::Open),
            };
            next.push(Entry::new(id, af, state));
        }
        for (_, mut e) in previous_by_id {
            if !projection.zero_population
                && content_audit_population_key(&e.af) == Some(projection.population_key.as_str())
            {
                e.state = FindingLifecycle::Fixed;
            }
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.reindex();
    }
}
