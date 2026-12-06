//! Registry-owned trait objects and registration-time capability adapters.
//!
//! Lane implementations are plain values. Registration puts each value behind
//! one shared, single-threaded cell and hands the registry a core mailbox
//! trait object plus only the capability trait objects the lane explicitly
//! selects. The shell never downcasts a module or matches on its identity.

use super::{
    ActivationPort, CommandPort, ContentAuditEvidencePort, DialogPort, EventIngestPort,
    ImportHandoffPort, LinkAuditEvidencePort, Module, ModuleSpec, NounAttrProjectionPort,
    NounProjectionPort, RailBadgePort, ReadingLinkPort, RowReferencePort, SelectionInputPort,
    SnapshotLoadPort, StableNounProjectionPort, ViewportPort,
};
use crate::command::ContentAuditJob;
use std::cell::RefCell;
use std::rc::Rc;

/// Shared ownership backing every trait object for one registered lane.
/// Registry use is confined to the shell thread; port calls are short and
/// non-reentrant, so ordinary `RefCell` borrow discipline is enough.
struct Shared<T>(Rc<RefCell<T>>);

impl<T> Shared<T> {
    fn new(value: T) -> Self {
        Self(Rc::new(RefCell::new(value)))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Module> Module for Shared<T> {
    fn spec(&self) -> ModuleSpec {
        self.0.borrow().spec()
    }

    fn nav(&self) -> super::NavModel {
        self.0.borrow().nav()
    }

    fn list_len(&self, nav: Option<&str>) -> usize {
        self.0.borrow().list_len(nav)
    }

    fn row(&self, nav: Option<&str>, index: usize) -> super::RowModel {
        self.0.borrow().row(nav, index)
    }

    fn index_of_key(&self, nav: Option<&str>, key: &str) -> Option<usize> {
        self.0.borrow().index_of_key(nav, key)
    }

    fn reading(&self, key: &str) -> super::ReadingModel {
        self.0.borrow().reading(key)
    }

    fn inspector(&self, key: &str) -> super::InspectorModel {
        self.0.borrow().inspector(key)
    }
}

impl<T: EventIngestPort> EventIngestPort for Shared<T> {
    fn ingest(&mut self, env: &cv_core::events::Envelope) -> bool {
        self.0.borrow_mut().ingest(env)
    }

    fn ingest_stamped(&mut self, env: &cv_core::events::Envelope, causal: u64) -> bool {
        self.0.borrow_mut().ingest_stamped(env, causal)
    }

    fn take_owed(&mut self) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().take_owed()
    }
}

impl<T: SnapshotLoadPort> SnapshotLoadPort for Shared<T> {
    fn load(&mut self, snap: &super::ProjectSnapshot) -> bool {
        self.0.borrow_mut().load(snap)
    }

    fn take_owed(&mut self) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().take_owed()
    }
}

impl<T: ActivationPort> ActivationPort for Shared<T> {
    fn activated(&mut self) {
        self.0.borrow_mut().activated();
    }
}

impl<T: NounProjectionPort> NounProjectionPort for Shared<T> {
    fn noun(&self, key: &str) -> Option<cv_core::id::NounId> {
        self.0.borrow().noun(key)
    }
}

impl<T: StableNounProjectionPort> StableNounProjectionPort for Shared<T> {
    fn key_for(&self, noun: &cv_core::id::NounId) -> Option<String> {
        self.0.borrow().key_for(noun)
    }
}

impl<T: NounAttrProjectionPort> NounAttrProjectionPort for Shared<T> {
    fn attr_rows(&self) -> Vec<cv_core::id::NounAttrRow> {
        self.0.borrow().attr_rows()
    }
}

impl<T: SelectionInputPort> SelectionInputPort for Shared<T> {
    fn select(&mut self, key: Option<&str>) {
        self.0.borrow_mut().select(key);
    }
}

impl<T: CommandPort> CommandPort for Shared<T> {
    fn commands(&self) -> Vec<crate::command::CommandSpec> {
        self.0.borrow().commands()
    }

    fn row_actions(&self, key: &str) -> Vec<crate::command::CommandSpec> {
        self.0.borrow().row_actions(key)
    }

    fn run(&mut self, command: &str) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().run(command)
    }
}

impl<T: DialogPort> DialogPort for Shared<T> {
    fn answer(
        &mut self,
        command: &str,
        answer: &crate::dialog::DialogAnswer,
    ) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().answer(command, answer)
    }
}

impl<T: ViewportPort> ViewportPort for Shared<T> {
    fn has_viewport(&self, nav: Option<&str>) -> bool {
        self.0.borrow().has_viewport(nav)
    }

    fn viewport(&self, nav: Option<&str>) -> Option<crate::viewport::ViewportModel> {
        self.0.borrow().viewport(nav)
    }

    fn viewport_input(
        &mut self,
        nav: Option<&str>,
        input: crate::viewport::ViewportInput,
    ) -> crate::viewport::ViewportInputOutcome {
        self.0.borrow_mut().viewport_input(nav, input)
    }
}

impl<T: ImportHandoffPort> ImportHandoffPort for Shared<T> {
    fn import_started(
        &mut self,
        requested: &str,
        job: &crate::command::ImportJob,
    ) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().import_started(requested, job)
    }

    fn import_finished(&mut self, job: &crate::command::ImportJob) -> Vec<crate::command::Intent> {
        self.0.borrow_mut().import_finished(job)
    }
}

impl<T: LinkAuditEvidencePort> LinkAuditEvidencePort for Shared<T> {
    fn merge_link_audit(
        &mut self,
        run_id: &str,
        findings: &[crate::modules::audit::LinkAuditEvidence],
    ) {
        self.0.borrow_mut().merge_link_audit(run_id, findings);
    }
}

impl<T: ContentAuditEvidencePort> ContentAuditEvidencePort for Shared<T> {
    fn merge_content_audit(&mut self, evidence: crate::modules::audit::ContentAuditEvidence) {
        self.0.borrow_mut().merge_content_audit(evidence);
    }

    fn content_audit_started(&mut self, requested: &str, job: &ContentAuditJob) {
        self.0.borrow_mut().content_audit_started(requested, job);
    }

    fn content_audit_finished(
        &mut self,
        job: &ContentAuditJob,
        summary: &cv_core::events::shell::ContentAuditRunSummary,
    ) {
        self.0.borrow_mut().content_audit_finished(job, summary);
    }
}

impl<T: RowReferencePort> RowReferencePort for Shared<T> {
    fn contains(&self, key: &str) -> bool {
        self.0.borrow().contains(key)
    }

    fn link(&self, key: &str) -> Option<super::Link> {
        self.0.borrow().link(key)
    }

    fn source(&self, key: &str) -> Option<String> {
        self.0.borrow().source(key)
    }
}

impl<T: ReadingLinkPort> ReadingLinkPort for Shared<T> {
    fn reading_links(&self, key: &str) -> std::collections::BTreeMap<String, super::Link> {
        self.0.borrow().reading_links(key)
    }
}

impl<T: RailBadgePort> RailBadgePort for Shared<T> {
    fn badge(&self) -> Option<u64> {
        self.0.borrow().badge()
    }
}

/// One registered lane and the capability trait objects it explicitly exposed.
pub struct ModuleEntry {
    module: Box<dyn Module>,
    event_ingest: Option<Box<dyn EventIngestPort>>,
    snapshot_load: Option<Box<dyn SnapshotLoadPort>>,
    activation: Option<Box<dyn ActivationPort>>,
    noun_projection: Option<Box<dyn NounProjectionPort>>,
    stable_noun_projection: Option<Box<dyn StableNounProjectionPort>>,
    noun_attr_projection: Option<Box<dyn NounAttrProjectionPort>>,
    selection_input: Option<Box<dyn SelectionInputPort>>,
    commands: Option<Box<dyn CommandPort>>,
    dialogs: Option<Box<dyn DialogPort>>,
    viewport: Option<Box<dyn ViewportPort>>,
    import_handoff: Option<Box<dyn ImportHandoffPort>>,
    link_audit_evidence: Option<Box<dyn LinkAuditEvidencePort>>,
    content_audit_evidence: Option<Box<dyn ContentAuditEvidencePort>>,
    row_references: Option<Box<dyn RowReferencePort>>,
    reading_links: Option<Box<dyn ReadingLinkPort>>,
    rail_badge: Option<Box<dyn RailBadgePort>>,
}

impl ModuleEntry {
    pub fn module(&self) -> &dyn Module {
        self.module.as_ref()
    }

    pub fn event_ingest(&mut self) -> Option<&mut (dyn EventIngestPort + 'static)> {
        self.event_ingest.as_deref_mut()
    }

    pub fn snapshot_load(&mut self) -> Option<&mut (dyn SnapshotLoadPort + 'static)> {
        self.snapshot_load.as_deref_mut()
    }

    pub fn activation(&mut self) -> Option<&mut (dyn ActivationPort + 'static)> {
        self.activation.as_deref_mut()
    }

    pub fn noun_projection(&self) -> Option<&dyn NounProjectionPort> {
        self.noun_projection.as_deref()
    }

    pub fn stable_noun_projection(&self) -> Option<&dyn StableNounProjectionPort> {
        self.stable_noun_projection.as_deref()
    }

    pub fn noun_attr_projection(&self) -> Option<&dyn NounAttrProjectionPort> {
        self.noun_attr_projection.as_deref()
    }

    pub fn selection_input(&mut self) -> Option<&mut (dyn SelectionInputPort + 'static)> {
        self.selection_input.as_deref_mut()
    }

    pub fn command_catalog(&self) -> Option<&dyn CommandPort> {
        self.commands.as_deref()
    }

    pub fn command_handler(&mut self) -> Option<&mut (dyn CommandPort + 'static)> {
        self.commands.as_deref_mut()
    }

    pub fn dialog_handler(&mut self) -> Option<&mut (dyn DialogPort + 'static)> {
        self.dialogs.as_deref_mut()
    }

    pub fn viewport(&self) -> Option<&dyn ViewportPort> {
        self.viewport.as_deref()
    }

    pub fn viewport_input(&mut self) -> Option<&mut (dyn ViewportPort + 'static)> {
        self.viewport.as_deref_mut()
    }

    pub fn import_handoff(&mut self) -> Option<&mut (dyn ImportHandoffPort + 'static)> {
        self.import_handoff.as_deref_mut()
    }

    pub fn link_audit_evidence(&mut self) -> Option<&mut (dyn LinkAuditEvidencePort + 'static)> {
        self.link_audit_evidence.as_deref_mut()
    }

    pub fn content_audit_evidence(
        &mut self,
    ) -> Option<&mut (dyn ContentAuditEvidencePort + 'static)> {
        self.content_audit_evidence.as_deref_mut()
    }

    pub fn row_references(&self) -> Option<&dyn RowReferencePort> {
        self.row_references.as_deref()
    }

    pub fn reading_links(&self) -> Option<&dyn ReadingLinkPort> {
        self.reading_links.as_deref()
    }

    pub fn rail_badge(&self) -> Option<&dyn RailBadgePort> {
        self.rail_badge.as_deref()
    }
}

/// A fully built registration. `ModuleRegistration`'s typed builder methods
/// are available only when the lane value implements the corresponding port.
pub struct RegisteredModule {
    entry: ModuleEntry,
}

pub struct ModuleRegistration<T: Module + 'static> {
    shared: Shared<T>,
    entry: ModuleEntry,
}

impl<T: Module + 'static> ModuleRegistration<T> {
    pub fn new(module: T) -> Self {
        let shared = Shared::new(module);
        Self {
            shared: shared.clone(),
            entry: ModuleEntry {
                module: Box::new(shared),
                event_ingest: None,
                snapshot_load: None,
                activation: None,
                noun_projection: None,
                stable_noun_projection: None,
                noun_attr_projection: None,
                selection_input: None,
                commands: None,
                dialogs: None,
                viewport: None,
                import_handoff: None,
                link_audit_evidence: None,
                content_audit_evidence: None,
                row_references: None,
                reading_links: None,
                rail_badge: None,
            },
        }
    }

    pub fn with_event_ingest(mut self) -> Self
    where
        T: EventIngestPort + 'static,
    {
        self.entry.event_ingest = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_snapshot_load(mut self) -> Self
    where
        T: SnapshotLoadPort + 'static,
    {
        self.entry.snapshot_load = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_activation(mut self) -> Self
    where
        T: ActivationPort + 'static,
    {
        self.entry.activation = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_noun_projection(mut self) -> Self
    where
        T: NounProjectionPort + 'static,
    {
        self.entry.noun_projection = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_stable_noun_projection(mut self) -> Self
    where
        T: StableNounProjectionPort + 'static,
    {
        // Stable lookup is a refinement of the forward noun projection, so
        // registering it exposes both halves of that capability.
        self.entry.noun_projection = Some(Box::new(self.shared.clone()));
        self.entry.stable_noun_projection = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_noun_attr_projection(mut self) -> Self
    where
        T: NounAttrProjectionPort + 'static,
    {
        self.entry.noun_projection = Some(Box::new(self.shared.clone()));
        self.entry.noun_attr_projection = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_selection_input(mut self) -> Self
    where
        T: SelectionInputPort + 'static,
    {
        self.entry.selection_input = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_commands(mut self) -> Self
    where
        T: CommandPort + 'static,
    {
        self.entry.commands = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_dialogs(mut self) -> Self
    where
        T: DialogPort + 'static,
    {
        self.entry.commands = Some(Box::new(self.shared.clone()));
        self.entry.dialogs = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_viewport(mut self) -> Self
    where
        T: ViewportPort + 'static,
    {
        self.entry.viewport = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_import_handoff(mut self) -> Self
    where
        T: ImportHandoffPort + 'static,
    {
        self.entry.import_handoff = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_link_audit_evidence(mut self) -> Self
    where
        T: LinkAuditEvidencePort + 'static,
    {
        self.entry.link_audit_evidence = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_content_audit_evidence(mut self) -> Self
    where
        T: ContentAuditEvidencePort + 'static,
    {
        self.entry.content_audit_evidence = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_row_references(mut self) -> Self
    where
        T: RowReferencePort + 'static,
    {
        self.entry.row_references = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_reading_links(mut self) -> Self
    where
        T: ReadingLinkPort + 'static,
    {
        self.entry.reading_links = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn with_rail_badge(mut self) -> Self
    where
        T: RailBadgePort + 'static,
    {
        self.entry.rail_badge = Some(Box::new(self.shared.clone()));
        self
    }

    pub fn build(self) -> RegisteredModule {
        RegisteredModule { entry: self.entry }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryError {
    DuplicateId(&'static str),
}

/// Module registry, filled by the generated `modules::register_all`.
/// Order is by slot then id, independent of registration order.
#[derive(Default)]
pub struct Registry {
    modules: Vec<ModuleEntry>,
}

impl Registry {
    pub fn register(&mut self, m: RegisteredModule) -> Result<(), RegistryError> {
        let spec = m.entry.module().spec();
        if self.modules.iter().any(|x| x.module().spec().id == spec.id) {
            return Err(RegistryError::DuplicateId(spec.id));
        }
        self.modules.push(m.entry);
        self.modules
            .sort_by_key(|x| (x.module().spec().slot, x.module().spec().id));
        Ok(())
    }

    pub fn with_all() -> Self {
        let mut r = Self::default();
        crate::modules::register_all(&mut r);
        r
    }

    /// Unregister `id`; returns whether it was registered.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.modules.len();
        self.modules.retain(|m| m.module().spec().id != id);
        self.modules.len() != before
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&dyn Module> {
        self.modules.get(i).map(ModuleEntry::module)
    }

    pub fn entry(&self, i: usize) -> Option<&ModuleEntry> {
        self.modules.get(i)
    }

    pub fn entry_mut(&mut self, i: usize) -> Option<&mut ModuleEntry> {
        self.modules.get_mut(i)
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.modules.iter().position(|m| m.module().spec().id == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn Module> {
        self.modules.iter().map(ModuleEntry::module)
    }

    pub fn entries_mut(&mut self) -> impl Iterator<Item = &mut ModuleEntry> {
        self.modules.iter_mut()
    }
}
