//! Live checks against a REAL pinned `boris-migration-lab`. Ignored by
//! default; run with
//! `CV_MIGRATION_LAB_BIN=/path/to/boris-migration-lab cargo test -p cv-engine --test lab_live -- --ignored`.
//! The binary must sit in its checkout (`<checkout>/zig-out/bin/`), which
//! is where `scripts/fetch-migration-lab.sh` builds it: the fixtures come
//! from `<checkout>/fixtures/`. The pin-skew check also needs
//! `CV_BORIS_BIN` pointing at the pinned Boris.

use cv_core::engine::ExitClass;
use cv_engine::lab::{self, LabExit, LabIdentity, LabRun, PINNED};
use cv_engine::locate::Locator;
use cv_engine::proc::CancelToken;
use cv_engine::verbs::run_argv;
use std::path::{Path, PathBuf};

fn pinned_lab() -> LabIdentity {
    let cwd = std::env::temp_dir();
    lab::locate(&lab::locator_from_env(&cwd), &cwd, PINNED).expect("pinned lab")
}

fn lab_fixture(lab: &LabIdentity, rel: &str) -> PathBuf {
    let checkout = lab
        .path
        .ancestors()
        .nth(3)
        .expect("binary under <checkout>/zig-out/bin");
    let p = checkout.join("fixtures").join(rel);
    assert!(p.exists(), "lab fixture missing: {p:?}");
    p
}

fn run(lab: &LabIdentity, mode: &str, flag: &str, fixture: &str, out: PathBuf) -> lab::LabOutput {
    let run = LabRun {
        mode: lab::mode(mode).unwrap(),
        inputs: vec![(flag.into(), lab_fixture(lab, fixture))],
        extras: Vec::new(),
        out,
    };
    lab::run(lab, &run, &CancelToken::new()).unwrap()
}

#[test]
#[ignore = "needs the pinned lab via CV_MIGRATION_LAB_BIN"]
fn live_pinned_lab_converts_one_fixture_into_a_temp_dir() {
    let lab = pinned_lab();
    // Deliberately not canonicalized: on macOS this is under /var → /private/var,
    // which the lab refuses unless the adapter resolves it.
    let tmp = tempfile::tempdir().unwrap();
    let done = run(
        &lab,
        "jekyll",
        "--root",
        "mini-jekyll",
        tmp.path().join("imports").join("run-1"),
    );
    eprintln!("argv: {:?}\nstderr: {}", done.run.argv, done.stderr);
    assert_eq!(done.exit, LabExit::Ok, "{}", done.stderr);
    for f in ["content", "report.json", "REPORT.md"] {
        assert!(done.run.out.join(f).exists(), "{f}");
    }
    assert!(done.stderr.contains("wrote"), "{}", done.stderr);
}

/// Probes recorded against the real pinned lab at
/// ab941b61e77fcf68ea53bd938e7de1a48bef2f28: symlinked spellings are refused
/// with a stable error name on stderr, and nothing is written. The exit
/// code varies by mode (2 for mode-specific input validation, 3 once
/// validateRoots runs) — the error NAME is the stable refusal signal,
/// which is why the adapter keys refusal detection on it instead of the
/// exit code. WordPress probes use `mini-wxr` so validateRoots itself fires.
/// Unix-only: the probe is built on `std::os::unix::fs::symlink`. Windows
/// cancellation and symlink behavior remain honestly unproven.
#[cfg(unix)]
#[test]
#[ignore = "needs the pinned lab via CV_MIGRATION_LAB_BIN"]
fn live_pinned_lab_refuses_symlinked_input_and_output() {
    let lab = pinned_lab();
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let wxr = lab_fixture(&lab, "mini-wxr/export.xml");

    // Symlinked input spelling: InputSymlink refusal, nothing written.
    let link_in = root.join("link-export.xml");
    std::os::unix::fs::symlink(&wxr, &link_in).unwrap();
    let out1 = root.join("out-input");
    let output = std::process::Command::new(&lab.path)
        .arg("--mode=wordpress")
        .arg(format!("--wxr={}", link_in.display()))
        .arg(format!("--out={}", out1.display()))
        .output()
        .unwrap();
    let code = output.status.code().unwrap();
    assert!(code == 2 || code == 3, "exit {code}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("InputSymlink"), "{stderr}");
    assert!(!out1.exists());

    // Symlinked output spelling: OutputSymlink refusal, nothing written —
    // including through the symlink target.
    let real_parent = root.join("real-parent");
    std::fs::create_dir_all(&real_parent).unwrap();
    let link_parent = root.join("link-parent");
    std::os::unix::fs::symlink(&real_parent, &link_parent).unwrap();
    let output = std::process::Command::new(&lab.path)
        .arg("--mode=wordpress")
        .arg(format!("--wxr={}", wxr.display()))
        .arg(format!("--out={}", link_parent.join("out2").display()))
        .output()
        .unwrap();
    let code = output.status.code().unwrap();
    assert!(code == 2 || code == 3, "exit {code}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("OutputSymlink"), "{stderr}");
    assert!(!real_parent.join("out2").exists());
}

#[test]
#[ignore = "needs the pinned lab via CV_MIGRATION_LAB_BIN"]
fn live_help_documents_every_allowlisted_mode_and_flag() {
    let lab = pinned_lab();
    let help = lab::help(&lab, &std::env::temp_dir(), &CancelToken::new()).unwrap();
    let modes_line = help
        .lines()
        .find(|l| l.trim_start().starts_with("--mode=MODE"))
        .expect("--mode line");
    let listed: Vec<&str> = modes_line
        .split_once("MODE")
        .unwrap()
        .1
        .split('|')
        .map(|m| m.split_whitespace().next().unwrap_or_default())
        .collect();
    for m in lab::MODES {
        assert!(
            listed.contains(&m.name),
            "--help does not list mode {}",
            m.name
        );
        for s in m.inputs {
            assert!(
                help.contains(&format!("{}=", s.flag)),
                "--help does not document {} (mode {})",
                s.flag,
                m.name
            );
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum BorisExpectation {
    Clean,
    GraphFailure(&'static [&'static str]),
}

struct EmitCase {
    mode: &'static str,
    flag: &'static str,
    fixture: &'static str,
    expectation: BorisExpectation,
}

const fn clean(mode: &'static str, flag: &'static str, fixture: &'static str) -> EmitCase {
    EmitCase {
        mode,
        flag,
        fixture,
        expectation: BorisExpectation::Clean,
    }
}

/// Emit modes whose fixture output the pinned Boris compiles clean.
const CLEAN: &[EmitCase] = &[
    clean("jekyll", "--root", "mini-jekyll"),
    clean("hugo", "--root", "mini-hugo"),
    clean("substack", "--root", "mini-substack"),
    clean("mkdocs", "--root", "mini-mkdocs"),
    clean("enex", "--root", "mini-enex"),
    clean("ghost", "--root", "mini-ghost"),
    clean("mastodon", "--root", "mini-mastodon"),
    clean("atproto", "--root", "mini-atproto"),
    clean("wordpress", "--wxr", "mini-wxr/export.xml"),
    clean("filed", "--filed-root", "mini-filed"),
    clean("instagram", "--dump", "mini-instagram"),
];

/// Emit modes whose fixture output fails Boris on graph or route checks,
/// never on frontmatter. The complete `error: E…` lines are recorded at
/// the pins in `fixtures/MANIFEST.toml` because reference and route targets
/// live in Boris's free-form diagnostic text.
const GRAPH_FAILURES: &[EmitCase] = &[
    EmitCase {
        mode: "obsidian",
        flag: "--vault",
        fixture: "mini-obsidian",
        expectation: BorisExpectation::GraphFailure(&[
            r#"error: EREFERENCEMISSING: Embeds.md:14:14: wiki-link target "Beta" not found in the page graph [Point the wiki-link at an existing page entity id, and if using #heading-id match a rendered heading id on that page]"#,
            r#"error: EREFERENCEMISSING: Embeds.md:16:26: wiki-link target "Attachments/diagram.png" not found in the page graph [Point the wiki-link at an existing page entity id, and if using #heading-id match a rendered heading id on that page]"#,
            r#"error: EREFERENCEMISSING: Embeds.md:18:17: wiki-link target "no-such.png" not found in the page graph [Point the wiki-link at an existing page entity id, and if using #heading-id match a rendered heading id on that page]"#,
            r#"error: EREFERENCESYNTAX: Notes/Alpha.md:24:10: malformed wiki-link near "Missing" [Use [[entity-id]], [[entity-id|label]], [[entity-id#heading-id]], or [[entity-id#heading-id|label]]; heading-id must be non-empty]"#,
            r#"error: EREFERENCESYNTAX: Notes/Suffix-Probe.md:11:19: malformed wiki-link near "Shared" [Use [[entity-id]], [[entity-id|label]], [[entity-id#heading-id]], or [[entity-id#heading-id|label]]; heading-id must be non-empty]"#,
            r#"error: EREFERENCESYNTAX: Templates/Nav.md:11:1: malformed [[…]] wiki-link [Use [[entity-id]], [[entity-id|label]], [[entity-id#heading-id]], or [[entity-id#heading-id|label]]; heading-id must be non-empty]"#,
        ]),
    },
    EmitCase {
        mode: "notion",
        flag: "--export",
        fixture: "mini-notion",
        expectation: BorisExpectation::GraphFailure(&[
            r#"error: EPARENTMISSING: Home/Tasks-Database/Row-Alpha.md:3:1: parent "Home/Tasks-Database" does not exist [Create the parent document or fix the parent id]"#,
        ]),
    },
    EmitCase {
        mode: "starlight",
        flag: "--root",
        fixture: "mini-starlight",
        expectation: BorisExpectation::GraphFailure(&[
            r#"error: EROUTEMISSING: features/alpha.html:93: href="./ghost" does not resolve to a published output [fix the path, or publish the file it names]"#,
            r#"error: EROUTEMISSING: features/beta.html:91: href="/en/tariffs" does not resolve to a published output [fix the path, or publish the file it names]"#,
            r#"error: EROUTEMISSING: installation.html:89: href="./linux" does not resolve to a published output [fix the path, or publish the file it names]"#,
        ]),
    },
];

/// Pin skew: the lab's parser gate pins Boris main `2eb2c915`, Capture
/// Vector pins Boris 2026.11.0. Each emit mode's output goes into a
/// `boris init` scaffold and through `validate` and `build`.
#[test]
#[ignore = "needs the pinned lab via CV_MIGRATION_LAB_BIN and boris via CV_BORIS_BIN"]
fn live_emit_output_is_accepted_by_the_pinned_boris() {
    let lab = pinned_lab();
    let tmp = tempfile::tempdir().unwrap();
    let boris = Locator::from_env(tmp.path())
        .locate(tmp.path(), cv_core::engine::BORIS_PIN)
        .expect("pinned boris");
    let never = CancelToken::new();
    let mut failures = Vec::new();
    for set in [CLEAN, GRAPH_FAILURES] {
        for case in set {
            let done = run(
                &lab,
                case.mode,
                case.flag,
                case.fixture,
                tmp.path().join(case.mode),
            );
            assert_eq!(done.exit, LabExit::Ok, "{}: {}", case.mode, done.stderr);
            let site = tmp.path().join(format!("site-{}", case.mode));
            let init = run_argv(
                &boris.path,
                tmp.path(),
                &["init".into(), site.to_string_lossy().into_owned()],
                &never,
            )
            .unwrap();
            assert_eq!(init.outcome.class(), Some(ExitClass::Ok), "{}", init.stderr);
            std::fs::remove_dir_all(site.join("content")).unwrap();
            copy_tree(&done.run.out.join("content"), &site.join("content"));
            for verb in [&["validate"][..], &["build", "--profile", "boris.json"][..]] {
                let args: Vec<String> = verb.iter().map(|s| s.to_string()).collect();
                let v = run_argv(&boris.path, &site, &args, &never).unwrap();
                let errors = boris_error_lines(&v.stderr);
                eprintln!("{} {verb:?}: {:?} {errors:?}", case.mode, v.outcome);
                let class = v.outcome.class();
                let ok = match case.expectation {
                    BorisExpectation::Clean => class == Some(ExitClass::Ok) && errors.is_empty(),
                    BorisExpectation::GraphFailure(expected) => {
                        class == Some(ExitClass::ContentFailure) && errors.as_slice() == expected
                    }
                };
                if !ok {
                    failures.push(format!(
                        "{} {verb:?}: {:?}\nexpectation: {:?}\n{}",
                        case.mode, v.outcome, case.expectation, v.stderr
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Boris `error: E…` lines in emission order. Route errors carry no
/// column, so `StderrDiagnostic` does not parse them; the complete line is
/// the pinned evidence because it carries the reference or route target.
fn boris_error_lines(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter(|line| line.starts_with("error: E"))
        .collect()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}
