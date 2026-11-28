use cv_core::id::StableId;
use cv_core::store::{Namespace, Predicate, Reply, Store, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// The `Store` the shell runs before a workspace binds a `DiskStore`
/// (and when the on-disk store refuses to open): journaled evidence has
/// nowhere durable to go, so it lives in memory for the session and is
/// never attributed to the wrong project.
#[derive(Default)]
pub struct EphemeralStore {
    inner: Mutex<BTreeMap<(Namespace, StableId), Value>>,
}

impl EphemeralStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for EphemeralStore {
    fn put(&self, ns: &Namespace, key: &StableId, doc: &Value, reply: Reply<()>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((ns.clone(), key.clone()), doc.clone());
        reply(Ok(()));
    }

    fn get(&self, ns: &Namespace, key: &StableId, reply: Reply<Option<Value>>) {
        let value = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(ns.clone(), key.clone()))
            .cloned();
        reply(Ok(value));
    }

    fn query(&self, ns: &Namespace, pred: &Predicate, reply: Reply<Vec<Value>>) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let docs = inner
            .iter()
            .filter(|((n, _), _)| n == ns)
            .filter(|(_, doc)| pred.matches_json(doc))
            .map(|(_, doc)| doc.clone())
            .collect();
        reply(Ok(docs));
    }
}
