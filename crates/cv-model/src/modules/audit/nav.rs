use super::*;

impl AuditModule {
    pub(super) fn build_nav(&self) -> NavModel {
        let count = |k: &str| Some(self.view(Some(k)).len() as u64);
        let mut items: Vec<NavItem> = FIXED_VIEWS
            .iter()
            .map(|(k, l)| NavItem {
                key: (*k).into(),
                label: (*l).into(),
                count: count(k),
            })
            .collect();
        items.insert(
            1,
            NavItem {
                key: CONTENT_AUDIT_NAV.into(),
                label: "Content audit".into(),
                count: Some((4 + self.source_worklist_rows().len()) as u64),
            },
        );
        for filter in &self.saved_filters {
            let key = filter_view_key(&filter.id);
            items.push(NavItem {
                label: format!("Filter · {}", filter.name),
                count: count(&key),
                key,
            });
        }
        for (prefix, label) in [("pack:", "Pack"), ("rule:", "Rule"), ("noun:", "Page")] {
            for k in self.views.keys().filter(|k| k.starts_with(prefix)) {
                items.push(NavItem {
                    key: k.clone(),
                    label: format!("{label} · {}", &k[prefix.len()..]),
                    count: count(k),
                });
            }
        }
        NavModel { items }
    }
}
