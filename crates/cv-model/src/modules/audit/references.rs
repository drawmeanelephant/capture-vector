use super::*;

impl RowReferencePort for AuditModule {
    fn contains(&self, key: &str) -> bool {
        key == CONTENT_AUDIT_RUN_KEY || key == CONTENT_AUDIT_REPORT_KEY || self.entry(key).is_some()
    }

    fn link(&self, key: &str) -> Option<Link> {
        let entry = self.entry(key)?;
        let finding = &entry.af.finding;
        let s = &finding.subject.stable.0;
        if entry.af.pack == CONTENT_AUDIT_PACK {
            if finding.subject.kind != NounKind::register(noun_kind::PAGE) {
                return None;
            }
            let mut matches = self
                .snap
                .pages
                .iter()
                .filter(|p| p.explicit_id && p.id == *s);
            let page = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            return Some(Link {
                module: crate::modules::pages::ID,
                key: page.path.clone(),
                label: "Open source page".into(),
                nav: None,
            });
        }
        if let Some(d) = &entry.diagnostic
            && let Some(span) = &d.span
            && let Some(page) = self.snap.pages.iter().find(|page| page.path == span.path)
        {
            return Some(Link {
                module: crate::modules::pages::ID,
                key: page.path.clone(),
                label: "Open in Pages".into(),
                nav: None,
            });
        }
        let page = self
            .snap
            .pages
            .iter()
            .find(|p| p.id == *s || p.output.as_deref() == Some(s.as_str()))?;
        Some(Link {
            module: crate::modules::pages::ID,
            key: page.path.clone(),
            label: "Open source page".into(),
            nav: None,
        })
    }

    fn source(&self, _key: &str) -> Option<String> {
        None
    }
}

impl RailBadgePort for AuditModule {
    fn badge(&self) -> Option<u64> {
        (self.hashes.is_some() || !self.compiler_ids.is_empty()).then(|| self.open_count() as u64)
    }
}
