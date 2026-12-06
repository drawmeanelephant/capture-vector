use super::*;
use crate::dialog::{ActionTone, CHOICE, Choice, DialogAnswer, DialogKind, DialogSpec, Field};
use cv_core::store::{Op, Predicate, Term};

pub const FILTER_BUILD: &str = "audit.filter.build";
pub const FILTER_CLEAR: &str = "audit.filter.clear";
pub const FILTER_SAVE: &str = "audit.filter.save";
pub const FILTER_APPLY: &str = "audit.filter.apply";
pub const FILTER_DELETE: &str = "audit.filter.delete";

const FIELDS: &[&str] = &[
    "code",
    "pack",
    "severity",
    "status",
    "lifecycle",
    "tier",
    "subject",
    "subject_kind",
    "path",
    "summary",
    "message",
    "build",
    "line",
    "col",
    "stale",
    "fresh",
    "blocking",
];

const OPS: &[(&str, Op)] = &[
    ("=", Op::Eq),
    ("≠", Op::Ne),
    ("contains", Op::Contains),
    ("<", Op::Lt),
    ("≤", Op::Le),
    (">", Op::Gt),
    ("≥", Op::Ge),
];

pub fn filter_view_key(id: &StableId) -> String {
    format!("filter:{}", id.0)
}

fn value_for(field: &str, raw: &str) -> Result<AttrValue, String> {
    if !FIELDS.contains(&field) {
        return Err("choose one of the offered fields".into());
    }
    match field {
        "stale" | "fresh" | "blocking" => match raw {
            "true" => Ok(AttrValue::Bool(true)),
            "false" => Ok(AttrValue::Bool(false)),
            _ => Err(format!("{field} must be true or false")),
        },
        "line" | "col" => raw
            .parse::<i64>()
            .map(AttrValue::Int)
            .map_err(|_| format!("{field} must be an integer")),
        _ => Ok(AttrValue::Text(raw.into())),
    }
}

fn term_label(term: &Term) -> String {
    let op = OPS
        .iter()
        .find(|(_, op)| *op == term.op)
        .map(|(label, _)| *label)
        .unwrap_or("=");
    let value = match &term.value {
        AttrValue::Text(v) => v.clone(),
        AttrValue::Bool(v) => v.to_string(),
        AttrValue::Int(v) => v.to_string(),
        AttrValue::Float(v) => v.to_string(),
    };
    format!("{} {op} {value}", term.field)
}

fn draft_label(draft: &[Term]) -> String {
    if draft.is_empty() {
        "no terms".into()
    } else {
        draft
            .iter()
            .map(term_label)
            .collect::<Vec<_>>()
            .join(" and ")
    }
}

fn filter_choices(filters: &[SmartFilter]) -> Vec<Choice> {
    filters
        .iter()
        .map(|f| Choice {
            id: f.id.0.clone(),
            label: f.name.clone(),
        })
        .collect()
}

impl AuditModule {
    pub(super) fn filter_commands(&self) -> Vec<CommandSpec> {
        let empty = self.filter_draft.is_empty();
        let no_filters = self.saved_filters.is_empty();
        vec![
            CommandSpec::new(FILTER_BUILD, "Build audit smart filter…"),
            CommandSpec::new(FILTER_SAVE, "Save audit smart filter…")
                .disabled(empty.then(|| "add at least one filter term first".into())),
            CommandSpec::new(FILTER_CLEAR, "Clear audit smart-filter draft")
                .disabled(empty.then(|| "the smart-filter draft is empty".into())),
            CommandSpec::new(FILTER_APPLY, "Apply saved audit filter…")
                .disabled(no_filters.then(|| "save a smart filter first".into())),
            CommandSpec::new(FILTER_DELETE, "Delete saved audit filter…")
                .disabled(no_filters.then(|| "no saved smart filters".into())),
        ]
    }

    pub(super) fn run_filter_command(&mut self, command: &str) -> Option<Vec<Intent>> {
        match command {
            FILTER_BUILD => Some(vec![Intent::dialog(self.filter_form(None))]),
            FILTER_CLEAR => {
                self.filter_draft.clear();
                Some(vec![Intent::outcome("audit smart-filter draft cleared")])
            }
            FILTER_SAVE if !self.filter_draft.is_empty() => {
                let field = Field::text("name", "Name", "")
                    .placeholder("Compiler errors")
                    .hint("Saved filters are conjunctions over uniform Audit attributes.");
                Some(vec![Intent::dialog(
                    DialogSpec::new(
                        FILTER_SAVE,
                        "Name audit smart filter",
                        DialogKind::Prompt(field),
                    )
                    .body(format!("Terms: {}", draft_label(&self.filter_draft)))
                    .action("save", "Save", ActionTone::Primary)
                    .cancel("Cancel"),
                )])
            }
            FILTER_APPLY | FILTER_DELETE if !self.saved_filters.is_empty() => {
                let title = if command == FILTER_APPLY {
                    "Apply saved audit filter"
                } else {
                    "Delete saved audit filter"
                };
                let action = if command == FILTER_APPLY {
                    "apply"
                } else {
                    "delete"
                };
                let tone = if command == FILTER_APPLY {
                    ActionTone::Primary
                } else {
                    ActionTone::Danger
                };
                Some(vec![Intent::dialog(
                    DialogSpec::new(
                        command,
                        title,
                        DialogKind::Choose(filter_choices(&self.saved_filters)),
                    )
                    .action(
                        action,
                        if command == FILTER_APPLY {
                            "Apply"
                        } else {
                            "Delete"
                        },
                        tone,
                    )
                    .cancel("Cancel"),
                )])
            }
            FILTER_SAVE | FILTER_APPLY | FILTER_DELETE => Some(Vec::new()),
            _ => None,
        }
    }

    fn filter_form(&self, error: Option<(String, String)>) -> DialogSpec {
        let field_names: Vec<&str> = FIELDS.to_vec();
        let op_names: Vec<&str> = OPS.iter().map(|(label, _)| *label).collect();
        let mut spec = DialogSpec::new(
            FILTER_BUILD,
            "Build audit smart filter",
            DialogKind::Form(vec![
                Field::choice("field", "Field", &field_names, 0),
                Field::choice("op", "Operator", &op_names, 0),
                Field::text("value", "Value", "").placeholder("error"),
                Field::text("name", "Saved filter name", "").placeholder("Compiler errors"),
                Field::toggle("save", "Save as a smart mailbox", false),
            ]),
        )
        .body(format!(
            "Only bounded field/operator/value conjunctions are supported. Current draft: {}",
            draft_label(&self.filter_draft)
        ))
        .action("add", "Add term", ActionTone::Primary)
        .cancel("Cancel");
        if let Some((field, error)) = error {
            spec = spec.error_on(&field, error);
        }
        spec
    }

    pub(super) fn answer_filter(
        &mut self,
        command: &str,
        answer: &DialogAnswer,
    ) -> Option<Vec<Intent>> {
        match command {
            FILTER_BUILD => {
                if !answer.is("add") {
                    return Some(Vec::new());
                }
                let field = answer.text("field").unwrap_or_default();
                let op_label = answer.text("op").unwrap_or("=");
                let raw = answer.text("value").unwrap_or_default();
                let Some(op) = OPS
                    .iter()
                    .find(|(label, _)| *label == op_label)
                    .map(|(_, op)| *op)
                else {
                    return Some(vec![Intent::dialog(self.filter_form(Some((
                        "op".into(),
                        "choose one of the offered operators".into(),
                    ))))]);
                };
                let value = match value_for(field, raw) {
                    Ok(value) => value,
                    Err(error) => {
                        return Some(vec![Intent::dialog(
                            self.filter_form(Some(("value".into(), error))),
                        )]);
                    }
                };
                self.filter_draft.push(Term {
                    field: field.into(),
                    op,
                    value,
                });
                if answer
                    .values
                    .get("save")
                    .is_some_and(|v| matches!(v, crate::dialog::Value::Toggle(true)))
                {
                    Some(self.save_draft(answer.text("name").unwrap_or_default()))
                } else {
                    Some(vec![Intent::outcome(format!(
                        "filter term added; draft is {}",
                        draft_label(&self.filter_draft)
                    ))])
                }
            }
            FILTER_SAVE => {
                if !answer.is("save") {
                    return Some(Vec::new());
                }
                Some(self.save_draft(answer.text("name").unwrap_or_default()))
            }
            FILTER_APPLY => {
                if !answer.is("apply") {
                    return Some(Vec::new());
                }
                let id = answer.text(CHOICE).unwrap_or_default();
                let Some(filter) = self.saved_filters.iter().find(|f| f.id.0 == id) else {
                    return Some(vec![Intent::outcome("saved audit filter not found")]);
                };
                let nav = filter_view_key(&filter.id);
                let key = self
                    .view(Some(&nav))
                    .first()
                    .map(|&i| self.entries[i].id.clone())
                    .unwrap_or_else(|| format!("empty-filter:{nav}"));
                Some(vec![Intent::Reveal {
                    module: ID.into(),
                    key,
                    nav: Some(nav),
                }])
            }
            FILTER_DELETE => {
                if !answer.is("delete") {
                    return Some(Vec::new());
                }
                let id = answer.text(CHOICE).unwrap_or_default();
                let Some(filter) = self.saved_filters.iter().find(|f| f.id.0 == id).cloned() else {
                    return Some(vec![Intent::outcome("saved audit filter not found")]);
                };
                let result = self.port.delete_filter(&filter.id);
                match result {
                    Ok(()) => {
                        self.saved_filters.retain(|f| f.id != filter.id);
                        self.reindex();
                        Some(vec![Intent::outcome(format!(
                            "deleted smart mailbox {}",
                            filter.name
                        ))])
                    }
                    Err(err) => {
                        self.filter_error = Some(err.clone());
                        Some(vec![Intent::outcome(format!(
                            "smart mailbox not deleted: {err}"
                        ))])
                    }
                }
            }
            _ => None,
        }
    }

    fn save_draft(&mut self, typed_name: &str) -> Vec<Intent> {
        if self.filter_draft.is_empty() {
            return vec![Intent::outcome("add at least one filter term first")];
        }
        let predicate = Predicate {
            conj: self.filter_draft.clone(),
        };
        let label = draft_label(&predicate.conj);
        let name = if typed_name.trim().is_empty() {
            label.clone()
        } else {
            typed_name.trim().to_string()
        };
        let next = self
            .saved_filters
            .iter()
            .filter_map(|f| {
                f.id.0
                    .strip_prefix("filter-")
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .max()
            .unwrap_or(0)
            + 1;
        let filter = SmartFilter {
            id: StableId(format!("filter-{next}")),
            name: name.clone(),
            predicate,
        };
        match self.port.save_filter(&filter) {
            Ok(()) => {
                if let Some(existing) = self
                    .saved_filters
                    .iter_mut()
                    .find(|existing| existing.id == filter.id)
                {
                    *existing = filter.clone();
                } else {
                    self.saved_filters.push(filter);
                }
                self.filter_draft.clear();
                self.filter_error = None;
                self.reindex();
                vec![Intent::outcome(format!("saved smart mailbox {name}"))]
            }
            Err(err) => {
                self.filter_error = Some(err.clone());
                vec![Intent::outcome(format!("smart mailbox not saved: {err}"))]
            }
        }
    }
}
