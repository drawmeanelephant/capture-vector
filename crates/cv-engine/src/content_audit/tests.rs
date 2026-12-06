use super::*;

fn touch_exe(dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

fn scratch() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap();
    (t, root)
}

fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (t, base) = scratch();
    let root = base.join("workspace with spaces");
    let content = root.join("content");
    std::fs::create_dir_all(&content).unwrap();
    (t, root, content)
}

fn run(root: &Path, out: PathBuf) -> AuditRun {
    AuditRun {
        mode: AuditMode::Poetry,
        root: root.to_path_buf(),
        content_root: PathBuf::from("content"),
        out,
        policy: None,
        previous_report: None,
        rule_pack: None,
        previous_findings: None,
        collections: Vec::new(),
        format: AuditFormat::Json,
        fail_on: FailOn::Structural,
        quiet: false,
        revision: None,
        page_family: PageFamily::Markdown,
    }
}

#[test]
fn locator_uses_audit_names_in_boris_search_order() {
    let t = tempfile::tempdir().unwrap();
    let (b, pa, s) = (t.path().join("b"), t.path().join("p"), t.path().join("s"));
    let loc = Locator {
        env_override: None,
        bundled_dirs: vec![b.clone()],
        path_var: Some(std::env::join_paths([&pa]).unwrap()),
        sibling_dirs: vec![s.clone()],
    };
    touch_exe(&b, &crate::locate::exe_name());
    let sib = touch_exe(&s, &exe_name());
    assert_eq!(find(&loc).unwrap(), (EngineSource::SiblingCheckout, sib));
    let on_path = touch_exe(&pa, &exe_name());
    assert_eq!(find(&loc).unwrap(), (EngineSource::Path, on_path));
    let bundled = touch_exe(&b, &exe_name());
    assert_eq!(find(&loc).unwrap(), (EngineSource::Bundled, bundled));
    let env = touch_exe(&t.path().join("env"), "any-name");
    let loc = Locator {
        env_override: Some(env.clone()),
        ..loc
    };
    assert_eq!(find(&loc).unwrap(), (EngineSource::EnvOverride, env));
}

#[test]
fn absence_and_a_missing_override_are_typed() {
    let t = tempfile::tempdir().unwrap();
    let loc = Locator {
        path_var: Some(std::env::join_paths([t.path()]).unwrap()),
        ..Locator::default()
    };
    match find(&loc) {
        Err(AuditError::NotFound { searched }) => {
            assert_eq!(searched, vec![t.path().join(exe_name())]);
        }
        other => panic!("{other:?}"),
    }
    let missing = Locator {
        env_override: Some(t.path().join("nope")),
        ..loc
    };
    assert!(matches!(
        find(&missing),
        Err(AuditError::OverrideMissing(p)) if p == t.path().join("nope")
    ));
}

#[test]
fn sibling_checkout_is_only_searched_when_opted_in() {
    let root = Path::new("work").join("site");
    assert!(sibling_dirs(&root, false).is_empty());
    assert_eq!(
        sibling_dirs(&root, true),
        vec![
            Path::new("work")
                .join("boris-content-audit")
                .join("zig-out")
                .join("bin")
        ]
    );
}

#[test]
fn content_root_must_be_a_canonical_named_relative_directory() {
    assert_eq!(
        validate_content_root(Path::new("content")).unwrap(),
        PathBuf::from("content")
    );
    assert_eq!(
        validate_content_root(Path::new("nested//content/")).unwrap(),
        Path::new("nested").join("content")
    );
    for root_input in ["", ".", "./"] {
        assert!(
            matches!(
                validate_content_root(Path::new(root_input)),
                Err(AuditError::UnsupportedWorkspace { .. })
            ),
            "{root_input:?}"
        );
    }
    for bad in ["./content", "content/.", "a/./b"] {
        assert!(
            matches!(
                validate_content_root(Path::new(bad)),
                Err(AuditError::ContentRoot { .. })
            ),
            "{bad}"
        );
    }
    for bad in ["..", "content/../x", "/content"] {
        assert!(
            matches!(
                validate_content_root(Path::new(bad)),
                Err(AuditError::ContentRoot { .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn argv_is_typed_exact_and_preserves_user_value_bytes_as_values() {
    let (_t, root, _) = workspace();
    let policy = root.join("policy file.json");
    let previous = root.join("previous=report.json");
    std::fs::write(&policy, b"policy").unwrap();
    std::fs::write(&previous, b"previous").unwrap();
    let out = root.join("audit out");
    let collections = vec![
        "zeta".to_string(),
        "has space".to_string(),
        "-leading-dash".to_string(),
        "equals=inside".to_string(),
        "quote'inside\"".to_string(),
        "alpha".to_string(),
    ];
    let revision = "rev with spaces, equals=inside, quote'\" and -leading".to_string();
    let audit = AuditRun {
        policy: Some(policy.clone()),
        previous_report: Some(previous.clone()),
        collections: collections.clone(),
        format: AuditFormat::Json,
        fail_on: FailOn::Policy,
        quiet: true,
        revision: Some(revision.clone()),
        page_family: PageFamily::Textile,
        ..run(&root, out.clone())
    };
    let prepared = audit.prepare().unwrap();
    let mut want = vec![
        flag_value("--mode", OsStr::new("poetry")),
        flag_value("--root", root.as_os_str()),
        flag_value("--content-root", OsStr::new("content")),
        OsString::from("--textile"),
        flag_value("--out", out.as_os_str()),
        flag_value("--policy", policy.as_os_str()),
        flag_value("--previous-report", previous.as_os_str()),
    ];
    want.extend(
        collections
            .iter()
            .map(|c| flag_value("--collection", OsStr::new(c))),
    );
    want.push(flag_value("--format", OsStr::new("json")));
    want.push(OsString::from("--quiet"));
    want.push(flag_value("--fail-on", OsStr::new("policy")));
    want.push(flag_value("--revision", OsStr::new(&revision)));
    assert_eq!(prepared.argv, want);
}

#[test]
fn omitted_options_are_absent_from_argv() {
    let (_t, root, _) = workspace();
    let prepared = run(&root, root.join("out")).prepare().unwrap();
    let argv: Vec<String> = prepared
        .argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(argv.len(), 6, "{argv:?}");
    for forbidden in [
        "--policy",
        "--previous-report",
        "--collection",
        "--quiet",
        "--revision",
        "--textile",
        "--cooklang",
    ] {
        assert!(
            !argv.iter().any(|a| a.starts_with(forbidden)),
            "{forbidden}: {argv:?}"
        );
    }
}

#[test]
fn relative_root_output_policy_and_previous_report_are_refused() {
    let (_t, root, _) = workspace();
    let audit = run(Path::new("relative-workspace"), root.join("out"));
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::InputRelative { flag: "--root", .. })
    ));

    let mut audit = run(&root, PathBuf::from("relative-out"));
    assert!(matches!(audit.prepare(), Err(AuditError::OutPath { .. })));

    audit = run(&root, root.join("out"));
    audit.policy = Some(PathBuf::from("policy.json"));
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::InputRelative {
            flag: "--policy",
            ..
        })
    ));

    audit.policy = None;
    audit.previous_report = Some(PathBuf::from("report.json"));
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::InputRelative {
            flag: "--previous-report",
            ..
        })
    ));
    // The unused mut above is avoided by reusing the value in the final assertion.
    let _ = audit;
}

#[test]
fn dotdot_path_spellings_are_refused_before_spawn_spelling_validation() {
    let (_t, root, _) = workspace();
    let mut dotdot = root.as_os_str().to_os_string();
    for part in ["a", "..", "out"] {
        dotdot.push(std::path::MAIN_SEPARATOR_STR);
        dotdot.push(part);
    }
    assert!(matches!(
        run(&root, PathBuf::from(dotdot)).prepare(),
        Err(AuditError::OutPath { .. })
    ));

    let mut bad_root = root.as_os_str().to_os_string();
    bad_root.push(std::path::MAIN_SEPARATOR_STR);
    bad_root.push("..");
    assert!(matches!(
        run(Path::new(&bad_root), root.join("out")).prepare(),
        Err(AuditError::InputInvalid { flag: "--root", .. })
    ));
}

#[test]
fn output_and_content_overlap_is_refused_in_either_direction() {
    let (_t, root, content) = workspace();
    for out in [content.clone(), content.join("audit"), root.clone()] {
        assert!(
            matches!(
                run(&root, out.clone()).prepare(),
                Err(AuditError::Overlap { .. })
            ),
            "{out:?}"
        );
    }
    assert!(run(&root, root.join("content-adjacent")).prepare().is_ok());
}

#[test]
fn audit_stage_and_backup_siblings_are_protected_output_lanes() {
    let (_t, root, _) = workspace();
    for suffix in [STAGE_SUFFIX, BACKUP_SUFFIX] {
        let lane = root.join(format!("out{suffix}"));
        let nested = lane.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        for content_root in [lane.clone(), nested.clone()] {
            let rel = content_root.strip_prefix(&root).unwrap().to_path_buf();
            let mut audit = run(&root, root.join("out"));
            audit.content_root = rel;
            assert!(
                matches!(audit.prepare(), Err(AuditError::Overlap { .. })),
                "{content_root:?}"
            );
        }
    }
}

#[test]
fn read_only_policy_and_previous_report_may_reside_in_forbidden_output_lanes() {
    let (_t, root, content) = workspace();
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let policy = content.join("policy.json");
    let previous = out.join("report.json");
    std::fs::write(&policy, b"policy").unwrap();
    std::fs::write(&previous, b"previous").unwrap();
    let mut audit = run(&root, out.clone());
    audit.policy = Some(policy);
    audit.previous_report = Some(previous.clone());
    let prepared = audit.prepare().unwrap();
    assert_eq!(prepared.previous_report, Some(previous));
}

#[cfg(unix)]
#[test]
fn symlinked_root_content_inputs_and_outputs_are_refused_not_followed() {
    let (_t, root, _) = workspace();
    let outside = root.parent().unwrap().join("outside");
    std::fs::create_dir_all(outside.join("content")).unwrap();
    let root_link = root.parent().unwrap().join("root-link");
    std::os::unix::fs::symlink(&root, &root_link).unwrap();
    assert!(matches!(
        run(&root_link, outside.join("out")).prepare(),
        Err(AuditError::InputSymlink { flag: "--root", .. })
    ));

    std::fs::remove_dir(root.join("content")).unwrap();
    std::os::unix::fs::symlink(outside.join("content"), root.join("content")).unwrap();
    assert!(matches!(
        run(&root, outside.join("out")).prepare(),
        Err(AuditError::InputSymlink {
            flag: "--content-root",
            ..
        })
    ));

    std::fs::remove_file(root.join("content")).unwrap();
    std::fs::create_dir(root.join("content")).unwrap();
    let real_policy = root.join("real-policy.json");
    let policy_link = root.join("policy-link.json");
    std::fs::write(&real_policy, b"policy").unwrap();
    std::os::unix::fs::symlink(&real_policy, &policy_link).unwrap();
    let mut audit = run(&root, outside.join("out"));
    audit.policy = Some(policy_link);
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::InputSymlink {
            flag: "--policy",
            ..
        })
    ));

    assert!(matches!(
        run(&root, root_link.join("out")).prepare(),
        Err(AuditError::OutPath { .. })
    ));
}

#[test]
fn input_kind_and_missing_input_are_typed_before_spawn() {
    let (_t, root, content) = workspace();
    let file_root = root.join("file-root");
    std::fs::write(&file_root, b"x").unwrap();
    assert!(matches!(
        run(&file_root, root.join("out")).prepare(),
        Err(AuditError::InputKind {
            expected: InputKind::Dir,
            ..
        })
    ));
    assert!(matches!(
        run(&root.join("missing"), root.join("out")).prepare(),
        Err(AuditError::InputPath { flag: "--root", .. })
    ));
    std::fs::remove_dir_all(&content).unwrap();
    assert!(matches!(
        run(&root, root.join("out")).prepare(),
        Err(AuditError::InputPath {
            flag: "--content-root",
            ..
        })
    ));
}

#[test]
fn scalar_values_reject_only_empty_and_nul_not_shellish_content() {
    let (_t, root, _) = workspace();
    let mut audit = run(&root, root.join("out"));
    audit.collections = vec!["-x --format=json eq=quote'\"".into()];
    audit.revision = Some(" explicit revision ".into());
    assert!(audit.prepare().is_ok());
    audit.collections = vec!["".into()];
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::ScalarValue {
            flag: "--collection",
            ..
        })
    ));
    audit.collections = vec!["ok".into()];
    audit.revision = Some("bad\0revision".into());
    assert!(matches!(
        audit.prepare(),
        Err(AuditError::ScalarValue {
            flag: "--revision",
            ..
        })
    ));
}

#[test]
fn existing_output_is_never_the_child_cwd() {
    let (_t, root, _) = workspace();
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let existing = run(&root, out.clone()).prepare().unwrap();
    assert_eq!(existing.out, out);
    assert_eq!(existing.cwd, root);

    let absent = run(&root, existing.out.join("missing")).prepare().unwrap();
    assert_eq!(absent.cwd, existing.out);
}

#[cfg(unix)]
#[test]
fn root_level_system_aliases_are_the_only_normalized_symlinks() {
    for alias in ["/tmp", "/var", "/etc"] {
        let aliased = Path::new(alias);
        let normalized = normalize_system_aliases(&aliased.join("x"));
        if std::fs::symlink_metadata(aliased)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            assert_ne!(normalized, aliased.join("x"), "{alias} is a symlink here");
            assert!(normalized.ends_with("x"));
            let deep = normalize_system_aliases(&aliased.join("a/b/c"));
            assert!(deep.ends_with("a/b/c"), "{deep:?}");
        } else {
            assert_eq!(normalized, aliased.join("x"));
        }
    }
    let (_t, root) = scratch();
    let real = root.join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(normalize_system_aliases(&link.join("x")), link.join("x"));
}

#[test]
fn audit_exit_classes_do_not_masquerade_unknown_endings_as_audit_outcomes() {
    for (code, exit) in [
        (0, AuditExit::CompletedNoSelectedFindings),
        (1, AuditExit::CompletedWithSelectedFindings),
        (2, AuditExit::UsageError),
        (3, AuditExit::IoOrOwnershipError),
        (4, AuditExit::ContractInputError),
        (5, AuditExit::SystemFailure),
        (137, AuditExit::SystemFailure),
        (0xC000_0005_u32 as i32, AuditExit::SystemFailure),
    ] {
        assert_eq!(
            AuditExit::from_outcome(ExitOutcome::Exited { code }, AuditMode::Poetry),
            Some(exit),
            "{code}"
        );
    }
    assert_eq!(
        AuditExit::from_outcome(ExitOutcome::Signaled { signal: 9 }, AuditMode::Poetry),
        Some(AuditExit::SystemFailure)
    );
    assert_eq!(
        AuditExit::from_outcome(ExitOutcome::Killed, AuditMode::Poetry),
        None
    );
    for code in [0, 1] {
        assert_eq!(
            AuditExit::from_outcome(ExitOutcome::Exited { code }, AuditMode::Generic),
            Some(if code == 0 {
                AuditExit::CompletedNoSelectedFindings
            } else {
                AuditExit::SystemFailure
            }),
            "generic exit {code}"
        );
    }
}

#[test]
fn expected_artifact_sets_are_the_format_union_with_marker_first() {
    let out = Path::new("out");
    let json = expected_artifacts(out, AuditMode::Poetry, AuditFormat::Json, false);
    assert_eq!(json.len(), 3);
    assert_eq!(json[0], out.join(OUTPUT_MARKER));
    assert!(json.contains(&out.join("report.json")));
    assert!(json.contains(&out.join("report.v2.json")));
    assert_eq!(
        expected_artifacts(out, AuditMode::Poetry, AuditFormat::Markdown, false).len(),
        2
    );
    assert_eq!(
        expected_artifacts(out, AuditMode::Poetry, AuditFormat::Html, false).len(),
        8
    );
    assert_eq!(
        expected_artifacts(out, AuditMode::Poetry, AuditFormat::All, false).len(),
        11
    );
}

#[test]
fn artifact_scan_rejects_zero_length_required_files() {
    let (_t, root) = scratch();
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join(OUTPUT_MARKER), OUTPUT_MARKER_BYTES).unwrap();
    std::fs::write(out.join("report.json"), b"").unwrap();
    std::fs::write(out.join("report.v2.json"), b"json v2 artifact\n").unwrap();
    let expected = expected_artifacts(&out, AuditMode::Poetry, AuditFormat::Json, false);
    let scan = scan_artifacts(&expected);
    assert_eq!(scan.invalid, vec![out.join("report.json")]);
    assert!(scan.missing.is_empty());
}

#[test]
fn artifact_scan_requires_exact_marker_bytes_and_every_selected_file() {
    let (_t, root) = scratch();
    let out = root.join("out");
    let site = out.join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(out.join(OUTPUT_MARKER), OUTPUT_MARKER_BYTES).unwrap();
    std::fs::write(out.join("report.json"), b"json artifact\n").unwrap();
    std::fs::write(out.join("report.v2.json"), b"json v2 artifact\n").unwrap();
    let expected = expected_artifacts(&out, AuditMode::Poetry, AuditFormat::Json, false);
    let scan = scan_artifacts(&expected);
    assert_eq!(scan.present, expected);
    assert!(scan.missing.is_empty());
    assert!(scan.invalid.is_empty());

    std::fs::remove_file(out.join("report.v2.json")).unwrap();
    let scan = scan_artifacts(&expected);
    assert_eq!(scan.missing, vec![out.join("report.v2.json")]);
    assert!(scan.invalid.is_empty());

    std::fs::write(out.join("report.v2.json"), b"json v2 artifact\n").unwrap();
    std::fs::write(
        out.join(OUTPUT_MARKER),
        b"format=boris-content-audit\nschema_version=2\n",
    )
    .unwrap();
    let scan = scan_artifacts(&expected);
    assert_eq!(scan.invalid, vec![out.join(OUTPUT_MARKER)]);
    assert!(scan.missing.is_empty());
}
