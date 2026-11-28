//! `StubStore` — in-memory `Store` oracle for lane tests and conformance.
//! The JSONL-truth / SQLite-index duality doesn't exist here; the stub has
//! no persistence and production workspace journals use `cv_store::docs`.

use cv_core::id::StableId;
use cv_core::store::{Namespace, Predicate, Reply, Store, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Default)]
pub struct StubStore {
    inner: Mutex<BTreeMap<(Namespace, StableId), Value>>,
}

impl StubStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for StubStore {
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
