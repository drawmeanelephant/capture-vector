use cv_contracts::lab::{Disposition, Inventory, Report};

fn needs_review(d: &Disposition) -> bool {
    matches!(d, Disposition::HumanReview | Disposition::Unsupported)
}

static HUMAN_REVIEW: Disposition = Disposition::HumanReview;

pub(super) struct Entry<'a> {
    pub(super) tag: &'static str,
    pub(super) class: &'a Disposition,
    pub(super) source: String,
    pub(super) construct: String,
    pub(super) reason: String,
}

pub(super) fn report_entries(r: &Report) -> Vec<Entry<'_>> {
    let mut v = Vec::new();
    match r {
        Report::Hugo(h) => {
            for p in h.pages.iter().filter(|p| needs_review(&p.class)) {
                let reason = if p.notes.is_empty() && !p.dropped_keys.is_empty() {
                    format!("dropped keys: {}", p.dropped_keys.join(", "))
                } else {
                    p.notes.join("; ")
                };
                v.push(Entry {
                    tag: "page",
                    class: &p.class,
                    source: p.source.clone().unwrap_or_else(|| p.output.clone()),
                    construct: p.kind.clone(),
                    reason,
                });
            }
        }
        Report::Jekyll(j) => {
            for p in j.pages.iter().filter(|p| needs_review(&p.class)) {
                v.push(Entry {
                    tag: "page",
                    class: &p.class,
                    source: p.source_path.clone().unwrap_or_else(|| p.output.clone()),
                    construct: p.kind.clone(),
                    reason: p.review.join("; "),
                });
            }
            for n in j.not_emitted.iter().filter(|n| needs_review(&n.class)) {
                v.push(Entry {
                    tag: "not-emitted",
                    class: &n.class,
                    source: n.path.clone(),
                    construct: "not emitted".into(),
                    reason: n.reason.clone(),
                });
            }
        }
        Report::Ghost(g) => v.extend(finding_entries(&g.findings)),
        Report::MkDocs(m) => {
            for e in m.events.iter().filter(|e| needs_review(&e.class)) {
                v.push(Entry {
                    tag: "event",
                    class: &e.class,
                    source: e.page.clone(),
                    construct: e.construct.clone(),
                    reason: e.detail.clone(),
                });
            }
        }
        Report::Mastodon(m) => {
            for r in m.review.iter().filter(|r| needs_review(&r.class)) {
                v.push(Entry {
                    tag: "review",
                    class: &r.class,
                    source: r.page.clone(),
                    construct: "status".into(),
                    reason: r.reason.clone(),
                });
            }
        }
        Report::Astro(a) => {
            for r in &a.human_review {
                v.push(Entry {
                    tag: "review",
                    class: &HUMAN_REVIEW,
                    source: r.source_path.clone(),
                    construct: r.codes.join(", "),
                    reason: r.reason.clone(),
                });
            }
        }
        Report::Atproto(_) => {
            // The pinned ATProto report has no conversion-class rows; its
            // empty review array is the extent of the captured review evidence.
        }
        Report::Instagram(i) => {
            for p in i.pages.iter().filter(|p| needs_review(&p.conversion)) {
                v.push(Entry {
                    tag: "page",
                    class: &p.conversion,
                    source: p.source_json_path.clone(),
                    construct: p.kind.clone(),
                    reason: p.notes.join("; "),
                });
            }
        }
        Report::Notion(n) => {
            for r in &n.human_review {
                v.push(Entry {
                    tag: "review",
                    class: &HUMAN_REVIEW,
                    source: r.source_path.clone(),
                    construct: r.reason.clone(),
                    reason: r.detail.clone(),
                });
            }
        }
        Report::Tinderbox(t) => {
            for p in t.pages.iter().filter(|p| needs_review(&p.class)) {
                v.push(Entry {
                    tag: "page",
                    class: &p.class,
                    source: p.source_id.clone(),
                    construct: "note".into(),
                    reason: p.review.join("; "),
                });
            }
        }
        Report::Substack(s) => v.extend(finding_entries(&s.findings)),
        Report::Enex(e) => v.extend(finding_entries(&e.findings)),
        Report::Obsidian(o) => {
            for p in o.pages.iter().filter(|p| needs_review(&p.conversion)) {
                v.push(Entry {
                    tag: "page",
                    class: &p.conversion,
                    source: p.source_path.clone(),
                    construct: "note".into(),
                    reason: p.notes.join("; "),
                });
            }
        }
        Report::AssetFilename(_) => {
            // Aggregate counts are run evidence, not per-page human-review
            // dispositions; the manifests carry the detailed rows.
        }
        Report::WordPress(w) => {
            for p in w.pages.iter().filter(|p| needs_review(&p.conversion)) {
                v.push(Entry {
                    tag: "page",
                    class: &p.conversion,
                    source: p.output_path.clone(),
                    construct: p.post_type.clone(),
                    reason: p.feature_codes.join(", "),
                });
            }
        }
    }
    v
}

fn finding_entries(f: &[cv_contracts::lab::Finding]) -> Vec<Entry<'_>> {
    f.iter()
        .filter(|f| needs_review(&f.class))
        .map(|f| Entry {
            tag: "finding",
            class: &f.class,
            source: if f.entity_id.is_empty() {
                "(whole run)".into()
            } else {
                f.entity_id.clone()
            },
            construct: f.code.clone(),
            reason: f.detail.clone(),
        })
        .collect()
}

pub(super) fn inventory_entries(i: &Inventory) -> Vec<Entry<'_>> {
    match i {
        Inventory::Hugo(h) => h
            .pages
            .iter()
            .filter(|p| needs_review(&p.class))
            .map(|p| Entry {
                tag: "inventory-page",
                class: &p.class,
                source: p.path.clone(),
                construct: p.kind.clone(),
                reason: String::new(),
            })
            .collect(),
        _ => Vec::new(),
    }
}
