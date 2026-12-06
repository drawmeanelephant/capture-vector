//! Store port. This crate defines the channel-sink contract and
//! predicate semantics. `cv_store::docs::DiskStore` implements the port
//! on disk; `cv_fixtures::stub_store::StubStore` is the in-memory test
//! oracle. JSONL in `.cv/` is the source of truth. Any SQLite index lives
//! in OS app-data keyed by project id and is rebuildable. `store-corrupt`
//! recovery is delete + rebuild. Per-namespace migration tracks
//! `(namespace, version)` so lanes migrate independently.
//!
//! Boris IR is **never** persisted. `Arc<GraphDocument>` lives in memory,
//! and smart-mailbox conjunctions scan `NounAttrRow`s.

use crate::id::{AttrValue, StableId};
use serde::{Deserialize, Serialize};

pub type Value = serde_json::Value;

/// A lane-owned storage namespace (`research.*`, `publish.*`, …).
/// Migrations track `(namespace, version)` — no global integer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Namespace(pub String);

/// Comparison operators for smart-mailbox terms — the whole grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
}

/// `field op value` — a single predicate term over `NounAttrRow` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Term {
    pub field: String,
    pub op: Op,
    pub value: AttrValue,
}

/// Bounded conjunction only — no grammar, no joins, no regex.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Predicate {
    pub conj: Vec<Term>,
}

/// A user-named smart mailbox over `NounAttrRow` projections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartFilter {
    pub id: StableId,
    pub name: String,
    pub predicate: Predicate,
}

/// Effective saved filters plus a non-fatal store-scan disclosure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SmartFilterLoad {
    pub filters: Vec<SmartFilter>,
    pub warning: Option<String>,
}

impl Predicate {
    /// Evaluate against one attribute row. An indexed implementation must
    /// preserve these in-memory scan semantics.
    pub fn matches(&self, row: &crate::id::NounAttrRow) -> bool {
        self.conj.iter().all(|t| match row.fields.get(&t.field) {
            Some(v) => attr_cmp(v, &t.op, &t.value),
            None => false,
        })
    }

    /// Evaluate against a JSON document field-view with the exact same
    /// `attr_cmp` semantics as `matches`. Stores that project JSON documents
    /// must agree with `matches`. They delegate here instead of keeping
    /// their own comparator.
    pub fn matches_json(&self, doc: &serde_json::Value) -> bool {
        self.conj
            .iter()
            .all(|t| match doc.get(&t.field).and_then(json_attr) {
                Some(v) => attr_cmp(&v, &t.op, &t.value),
                None => false,
            })
    }
}

/// A JSON field as an `AttrValue`; non-scalar or non-matching values
/// are `None` (the term can't match, never coerced).
fn json_attr(v: &serde_json::Value) -> Option<AttrValue> {
    use serde_json::Value::*;
    match v {
        Bool(b) => Some(AttrValue::Bool(*b)),
        String(s) => Some(AttrValue::Text(s.clone())),
        Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .map(AttrValue::Int)
            .or_else(|| n.as_f64().map(AttrValue::Float)),
        _ => None,
    }
}

fn attr_cmp(v: &AttrValue, op: &Op, want: &AttrValue) -> bool {
    use AttrValue::*;
    match (op, v, want) {
        (Op::Eq, a, b) => a == b,
        (Op::Ne, a, b) => a != b,
        (Op::Contains, Text(h), Text(n)) => h.contains(n.as_str()),
        (Op::Lt, Int(a), Int(b)) => a < b,
        (Op::Le, Int(a), Int(b)) => a <= b,
        (Op::Gt, Int(a), Int(b)) => a > b,
        (Op::Ge, Int(a), Int(b)) => a >= b,
        (Op::Lt, Float(a), Float(b)) => a < b,
        (Op::Le, Float(a), Float(b)) => a <= b,
        (Op::Gt, Float(a), Float(b)) => a > b,
        (Op::Ge, Float(a), Float(b)) => a >= b,
        _ => false,
    }
}

/// One store outcome, delivered to the caller's sink. `put` success means
/// the record reached the implementation's commit point; it does not mean
/// merely that a request was accepted.
pub type Reply<T> = Box<dyn FnOnce(crate::Result<T>) + Send>;

/// Channel-sink store port. Methods return after queueing or applying
/// in-memory work only; they must not perform disk I/O or wait for another
/// thread. Implementations deliver exactly one reply for every accepted
/// call, and deliver queue-full/closed failures through the same reply.
/// This shape is what lets the rune loop issue store work without a
/// rendezvous while still learning the durable commit outcome.
pub trait Store: Send {
    fn put(&self, ns: &Namespace, key: &StableId, doc: &Value, reply: Reply<()>);
    fn get(&self, ns: &Namespace, key: &StableId, reply: Reply<Option<Value>>);
    fn query(&self, ns: &Namespace, pred: &Predicate, reply: Reply<Vec<Value>>);

    /// Test/maintenance rendezvous helper. Production shell code uses the
    /// channel-sink methods above; never call this from a UI frame.
    #[doc(hidden)]
    fn put_blocking(&self, ns: &Namespace, key: &StableId, doc: &Value) -> crate::Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.put(
            ns,
            key,
            doc,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.recv()
            .map_err(|_| crate::Error::Store("store reply dropped".into()))?
    }

    /// Test/maintenance rendezvous helper; never call from a UI frame.
    #[doc(hidden)]
    fn get_blocking(&self, ns: &Namespace, key: &StableId) -> crate::Result<Option<Value>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.get(
            ns,
            key,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.recv()
            .map_err(|_| crate::Error::Store("store reply dropped".into()))?
    }

    /// Test/maintenance rendezvous helper; never call from a UI frame.
    #[doc(hidden)]
    fn query_blocking(&self, ns: &Namespace, pred: &Predicate) -> crate::Result<Vec<Value>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.query(
            ns,
            pred,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.recv()
            .map_err(|_| crate::Error::Store("store reply dropped".into()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{AccountId, AttrValue, NounId, NounKind, noun_kind};
    use std::collections::BTreeMap;

    fn row(fields: &[(&str, AttrValue)]) -> crate::id::NounAttrRow {
        crate::id::NounAttrRow {
            noun: NounId {
                account: AccountId("a".into()),
                kind: NounKind::register(noun_kind::PAGE),
                stable: StableId("s".into()),
            },
            fields: fields
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn conjunction_semantics() {
        let r = row(&[
            ("status", AttrValue::Text("open".into())),
            ("count", AttrValue::Int(3)),
        ]);
        let p = Predicate {
            conj: vec![
                Term {
                    field: "status".into(),
                    op: Op::Eq,
                    value: AttrValue::Text("open".into()),
                },
                Term {
                    field: "count".into(),
                    op: Op::Gt,
                    value: AttrValue::Int(1),
                },
            ],
        };
        assert!(p.matches(&r));
        let p2 = Predicate {
            conj: vec![Term {
                field: "count".into(),
                op: Op::Lt,
                value: AttrValue::Int(1),
            }],
        };
        assert!(!p2.matches(&r));
        // missing field never matches
        let p3 = Predicate {
            conj: vec![Term {
                field: "absent".into(),
                op: Op::Eq,
                value: AttrValue::Bool(true),
            }],
        };
        assert!(!p3.matches(&r));
    }
}

#[cfg(test)]
mod json_tests {
    use super::*;

    #[test]
    fn json_projection_uses_attr_cmp_semantics_not_f64() {
        let p = Predicate {
            conj: vec![Term {
                field: "x".into(),
                op: Op::Eq,
                value: AttrValue::Float(3.0),
            }],
        };
        // Strict typing: JSON 3 is an Int — never f64-coerced equal.
        assert!(!p.matches_json(&serde_json::json!({"x": 3})));
        assert!(p.matches_json(&serde_json::json!({"x": 3.0})));
        // And range terms only compare same-typed numbers.
        let gt = Predicate {
            conj: vec![Term {
                field: "x".into(),
                op: Op::Gt,
                value: AttrValue::Int(2),
            }],
        };
        assert!(gt.matches_json(&serde_json::json!({"x": 3})));
        assert!(!gt.matches_json(&serde_json::json!({"x": 2.5})));
    }
}
