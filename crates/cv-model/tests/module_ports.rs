//! Structural coverage for the capability-port registry: the core lane
//! contract stands alone, and narrow handoffs are visible only on their lanes.

use cv_model::module::{
    InspectorModel, Link, Module, ModuleRegistration, ModuleSpec, NavModel, ReadingModel, Registry,
    RowModel, RowReferencePort, Slot,
};
use cv_model::workbench::Workbench;

struct CoreOnly;

impl Module for CoreOnly {
    fn spec(&self) -> ModuleSpec {
        ModuleSpec {
            id: "core-only",
            title: "Core only",
            slot: Slot::Extra,
        }
    }

    fn nav(&self) -> NavModel {
        NavModel::default()
    }

    fn list_len(&self, _nav: Option<&str>) -> usize {
        1
    }

    fn row(&self, _nav: Option<&str>, _index: usize) -> RowModel {
        RowModel {
            key: "row".into(),
            ..RowModel::default()
        }
    }

    fn reading(&self, key: &str) -> ReadingModel {
        ReadingModel {
            title: key.into(),
            ..ReadingModel::default()
        }
    }

    fn inspector(&self, _key: &str) -> InspectorModel {
        InspectorModel::default()
    }
}

struct Linker;

impl Module for Linker {
    fn spec(&self) -> ModuleSpec {
        ModuleSpec {
            id: "linker",
            title: "Linker",
            slot: Slot::Extra,
        }
    }

    fn nav(&self) -> NavModel {
        NavModel::default()
    }

    fn list_len(&self, _nav: Option<&str>) -> usize {
        1
    }

    fn row(&self, _nav: Option<&str>, _index: usize) -> RowModel {
        RowModel {
            key: "out".into(),
            ..RowModel::default()
        }
    }

    fn reading(&self, key: &str) -> ReadingModel {
        ReadingModel {
            title: key.into(),
            ..ReadingModel::default()
        }
    }

    fn inspector(&self, _key: &str) -> InspectorModel {
        InspectorModel::default()
    }
}

impl RowReferencePort for Linker {
    fn contains(&self, _key: &str) -> bool {
        true
    }

    fn link(&self, _key: &str) -> Option<Link> {
        Some(Link {
            module: "core-only",
            key: "row".into(),
            label: "core row".into(),
            nav: None,
        })
    }

    fn source(&self, _key: &str) -> Option<String> {
        None
    }
}

#[test]
fn a_lane_can_register_only_the_core_mailbox_contract() {
    let mut registry = Registry::default();
    registry
        .register(ModuleRegistration::new(CoreOnly).build())
        .expect("core-only module registers");

    let entry = registry.entry(0).expect("registered entry");
    assert_eq!(entry.module().row(None, 0).key, "row");
    assert!(entry.viewport().is_none());
    assert!(entry.row_references().is_none());
    assert!(entry.command_catalog().is_none());
    assert!(entry.noun_projection().is_none());
    assert!(entry.reading_links().is_none());
    assert!(entry.rail_badge().is_none());
}

#[test]
fn viewport_interaction_is_visible_only_on_graph() {
    let registry = Registry::with_all();
    for (i, module) in registry.iter().enumerate() {
        let exposed = registry
            .entry(i)
            .and_then(|entry| entry.viewport())
            .is_some();
        assert_eq!(
            exposed,
            module.spec().id == "graph",
            "viewport exposure for {}",
            module.spec().id
        );
    }
}

#[test]
fn import_handoff_is_visible_only_on_migrate() {
    let mut registry = Registry::with_all();
    for i in 0..registry.len() {
        let id = registry.get(i).expect("module").spec().id;
        let exposed = registry
            .entry_mut(i)
            .and_then(|entry| entry.import_handoff())
            .is_some();
        assert_eq!(exposed, id == "migrate", "import handoff exposure for {id}");
    }
}

#[test]
fn link_audit_evidence_is_visible_only_on_audit() {
    let mut registry = Registry::with_all();
    for i in 0..registry.len() {
        let id = registry.get(i).expect("module").spec().id;
        let exposed = registry
            .entry_mut(i)
            .and_then(|entry| entry.link_audit_evidence())
            .is_some();
        assert_eq!(exposed, id == "audit", "link-audit exposure for {id}");
    }
}

#[test]
fn content_audit_evidence_is_visible_only_on_audit() {
    let mut registry = Registry::with_all();
    for i in 0..registry.len() {
        let id = registry.get(i).expect("module").spec().id;
        let exposed = registry
            .entry_mut(i)
            .and_then(|entry| entry.content_audit_evidence())
            .is_some();
        assert_eq!(exposed, id == "audit", "content-audit exposure for {id}");
    }
}

#[test]
fn stable_noun_lookup_is_visible_only_where_rows_can_move() {
    let registry = Registry::with_all();
    for (i, module) in registry.iter().enumerate() {
        let exposed = registry
            .entry(i)
            .and_then(|entry| entry.stable_noun_projection())
            .is_some();
        assert_eq!(
            exposed,
            matches!(module.spec().id, "pages" | "graph"),
            "stable-noun exposure for {}",
            module.spec().id
        );
    }
}

#[test]
fn reading_links_are_visible_only_on_pages() {
    let registry = Registry::with_all();
    for (i, module) in registry.iter().enumerate() {
        let exposed = registry
            .entry(i)
            .and_then(|entry| entry.reading_links())
            .is_some();
        assert_eq!(
            exposed,
            module.spec().id == "pages",
            "reading-link exposure for {}",
            module.spec().id
        );
    }
}

#[test]
fn a_lane_without_row_references_keeps_the_legacy_contains_default() {
    let mut registry = Registry::default();
    registry
        .register(ModuleRegistration::new(CoreOnly).build())
        .expect("target registers");
    registry
        .register(
            ModuleRegistration::new(Linker)
                .with_row_references()
                .build(),
        )
        .expect("linking module registers");
    let linker = registry.index_of("linker").expect("linker index");
    let mut workbench = Workbench::new(registry);
    workbench.activate(linker);

    assert_eq!(
        workbench.link_for("out"),
        Some(Link {
            module: "core-only",
            key: "row".into(),
            label: "core row".into(),
            nav: None,
        })
    );
}
