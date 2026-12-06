use super::*;

fn runnable_policy() -> MemoryPolicyPort {
    let mut policy = MemoryPolicyPort {
        state: PolicyFileState::Present { bytes: 2 },
        ..MemoryPolicyPort::default()
    };
    policy.control.tool = ContentAuditToolState::Ready {
        source: "test override".into(),
    };
    policy
}

#[test]
fn content_audit_commands_expose_truthful_enablement_and_start_a_job() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(runnable_policy()),
    );
    let commands = m.commands();
    assert_eq!(
        commands
            .iter()
            .find(|c| c.id == RUN_CONTENT_AUDIT)
            .unwrap()
            .disabled,
        None
    );
    assert_eq!(
        commands
            .iter()
            .find(|c| c.id == OPEN_CONTENT_AUDIT_REPORT)
            .unwrap()
            .disabled
            .as_deref(),
        Some("complete a content audit first")
    );

    let intents = m.run(RUN_CONTENT_AUDIT);
    let job = intents
        .iter()
        .find_map(|intent| match intent {
            Intent::RunContentAudit(job) => Some(job),
            _ => None,
        })
        .expect("run command emits one shell-owned job");
    assert!(job.collections.is_empty());
    assert!(job.quiet);
    assert!(
        m.commands()
            .iter()
            .find(|c| c.id == RUN_CONTENT_AUDIT)
            .unwrap()
            .disabled
            .as_deref()
            .is_some_and(|why| why.contains("already running"))
    );
    assert_eq!(
        m.commands()
            .iter()
            .find(|c| c.id == CANCEL_CONTENT_AUDIT)
            .unwrap()
            .disabled,
        None
    );
}

#[test]
fn scoped_content_audit_dialog_starts_a_collection_filtered_job() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(runnable_policy()),
    );
    let intents = m.run(RUN_CONTENT_AUDIT_SCOPED);
    assert!(intents.iter().any(
        |intent| matches!(intent, Intent::Dialog(spec) if spec.id == CONTENT_AUDIT_COLLECTIONS)
    ));
    let mut values = std::collections::BTreeMap::new();
    values.insert(
        "collections".to_string(),
        crate::dialog::Value::Text("haikus, lorelog".into()),
    );
    let intents = m.answer(
        CONTENT_AUDIT_COLLECTIONS,
        &DialogAnswer {
            action: Some("run".into()),
            values,
            ..DialogAnswer::default()
        },
    );
    let job = intents
        .iter()
        .find_map(|intent| match intent {
            Intent::RunContentAudit(job) => Some(job),
            _ => None,
        })
        .expect("accepted dialog starts the scoped job");
    assert_eq!(job.collections, vec!["haikus", "lorelog"]);
}

#[test]
fn missing_policy_disables_content_audit_with_the_zero_population_boundary() {
    let mut policy = runnable_policy();
    policy.state = PolicyFileState::Absent;
    let m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(policy),
    );
    let why = m
        .commands()
        .into_iter()
        .find(|c| c.id == RUN_CONTENT_AUDIT)
        .unwrap()
        .disabled
        .unwrap();
    assert!(why.contains("without a policy nothing is audited"));
}

#[test]
fn source_audit_commands_expose_truthful_enablement_and_start_a_generic_job() {
    let mut policy = runnable_policy();
    policy.rule_pack_state = PolicyFileState::Present { bytes: 2 };
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(policy),
    );
    assert_eq!(
        m.commands()
            .iter()
            .find(|c| c.id == RUN_SOURCE_AUDIT)
            .unwrap()
            .disabled,
        None
    );
    let intents = m.run(RUN_SOURCE_AUDIT);
    let job = intents
        .iter()
        .find_map(|intent| match intent {
            Intent::RunContentAudit(job) => Some(job),
            _ => None,
        })
        .expect("source command emits one shell-owned job");
    assert_eq!(job.mode, crate::command::ContentAuditMode::Generic);
    assert!(job.collections.is_empty());
    assert!(job.quiet);
}

#[test]
fn missing_rule_pack_disables_generic_source_audit_without_inventing_rules() {
    let mut policy = runnable_policy();
    policy.rule_pack_state = PolicyFileState::Absent;
    let m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(policy),
    );
    let command = m
        .commands()
        .into_iter()
        .find(|c| c.id == RUN_SOURCE_AUDIT)
        .unwrap();
    assert!(
        command
            .disabled
            .as_deref()
            .is_some_and(|why| why.contains("never invents source-audit rules")),
        "{command:?}"
    );
    assert_eq!(
        command.disabled_action.as_ref().map(|a| a.command.as_str()),
        Some(SOURCE_AUDIT_SETUP)
    );
}
