use cv_core::engine::{CancelToken, EventSink, Verb};
use cv_engine::adopt::{self, AdoptionSource};
use cv_engine::locate::Locator;
use cv_engine::{EngineConfig, EngineScheduler, ProcessEngine, SeatPolicy};
use cv_store::imports::{self as store};
use std::path::{Path, PathBuf};

use super::cases::ModeCase;
use super::harness::{slash, walk_files};

pub(crate) fn landed_base(root: &Path, input: &str, subfolder: Option<&str>) -> PathBuf {
    match subfolder {
        Some(subfolder) => root.join(input).join(subfolder),
        None => root.join(input),
    }
}

pub(crate) fn assert_content_byte_identical(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    subfolder: Option<&str>,
) {
    let planned = adopt::plan(src, input, subfolder).unwrap();
    assert_eq!(planned.len(), src.files.len());
    for planned_file in &planned {
        assert_eq!(
            std::fs::read(root.join(&planned_file.target)).unwrap(),
            std::fs::read(&planned_file.source).unwrap(),
            "{}",
            planned_file.target
        );
    }

    let mut landed: Vec<String> = walk_files(&landed_base(root, input, subfolder))
        .iter()
        .map(|relative| slash(relative))
        .collect();
    landed.sort();
    assert_eq!(
        landed.as_slice(),
        case.expected_files,
        "the landed {} tree preserves the captured directory structure exactly",
        case.mode
    );
}

fn adopted_path(root: &Path, input: &str, relative: &str, subfolder: Option<&str>) -> PathBuf {
    let display = match subfolder {
        Some(subfolder) => format!("{subfolder}/{relative}"),
        None => relative.to_string(),
    };
    root.join(input).join(display)
}

pub(crate) fn assert_page_local_media_is_adopted(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    subfolder: Option<&str>,
) {
    let media: Vec<_> = src
        .files
        .iter()
        .filter(|file| !file.relative.ends_with(".md"))
        .collect();
    assert!(
        !media.is_empty(),
        "the pinned {} content candidate carries page-local media bytes",
        case.mode
    );
    for file in &media {
        assert!(
            file.relative.contains(".assets/"),
            "{} media is page-local: {}",
            case.mode,
            file.relative
        );
        let landed = adopted_path(root, input, &file.relative, subfolder);
        assert_eq!(
            std::fs::read(&landed).unwrap(),
            std::fs::read(&file.source).unwrap(),
            "{} media bytes landed byte-identically at {}",
            case.mode,
            landed.display()
        );
    }

    let adopted_text = |relative: &str| {
        std::fs::read_to_string(adopted_path(root, input, relative, subfolder)).unwrap()
    };
    match case.mode {
        "instagram" => {
            assert_eq!(
                media.len(),
                20,
                "the pinned Instagram capture carries page and archive-trunk media inside content/"
            );
            assert!(
                !src.out.join("theme/assets/media").exists()
                    && !src.out.join("assets/media").exists(),
                "the pinned Instagram capture no longer emits sibling media roots"
            );
            assert!(
                !root.join("theme/assets/media").exists() && !root.join("assets/media").exists(),
                "Instagram adoption leaves no sibling media roots outside the content input"
            );
            let post = adopted_text(
                "instagram/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant.md",
            );
            assert!(
                post.contains("![Simple photo post with #drawmeanelephant](2024-01-01-simple-photo-post-with-drawmeanelephant.assets/2024-01-01-simple-photo-post-with-drawmeanelephant-01.jpg)"),
                "the adopted Instagram post keeps its page-local media reference"
            );
            assert!(
                !post.contains("../../../../assets/media/"),
                "the adopted Instagram post no longer escapes the content tree"
            );
            let trunk = adopted_text("instagram.md");
            assert!(
                trunk.contains("img src=\"instagram.assets/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant-01.jpg\""),
                "the adopted Instagram archive trunk keeps its own deterministic media copy"
            );
            assert!(
                !trunk.contains("../assets/media/"),
                "the adopted Instagram archive trunk no longer escapes the content tree"
            );
        }
        "notion" => {
            assert_eq!(
                media.len(),
                2,
                "the pinned Notion capture duplicates shared media once per referencing page"
            );
            assert!(
                !src.out.join("media").exists(),
                "the pinned Notion capture no longer emits a sibling media tree"
            );
            assert!(
                !root.join("media").exists(),
                "Notion adoption leaves no sibling media tree outside the content input"
            );
            let home = adopted_text("Home.md");
            assert!(
                home.contains("![diagram](Home.assets/Home/Nested-Guide/diagram.png)"),
                "the adopted Notion home page keeps its page-local diagram reference"
            );
            assert!(
                !home.contains("../media/"),
                "the adopted Notion home page no longer escapes the content tree"
            );
            let nested = adopted_text("Home/Nested-Guide.md");
            assert!(
                nested.contains("![diagram](Nested-Guide.assets/Home/Nested-Guide/diagram.png)"),
                "the adopted nested Notion page keeps its own page-local diagram copy"
            );
            assert!(
                !nested.contains("../../media/"),
                "the adopted nested Notion page no longer escapes the content tree"
            );
        }
        mode => panic!("no page-local media expectation for {mode}"),
    }
}

pub(crate) fn assert_frontmatter_has_no_adoption_provenance(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    subfolder: Option<&str>,
) {
    for file in &src.files {
        if !file.relative.ends_with(".md") {
            continue;
        }
        let display = match subfolder {
            Some(subfolder) => format!("{subfolder}/{}", file.relative),
            None => file.relative.clone(),
        };
        let body = std::fs::read_to_string(root.join(input).join(display)).unwrap();
        assert!(
            body.starts_with("---\n"),
            "{} keeps Boris frontmatter",
            file.relative
        );
        assert!(
            body.contains("boris-migration-provenance"),
            "the pinned {} lab-authored provenance comment is preserved as captured content bytes in {}",
            case.mode,
            file.relative
        );
        let after_open = &body[4..];
        let end = after_open
            .find("\n---")
            .expect("the lab capture closes its frontmatter");
        let frontmatter = &after_open[..end];
        for line in frontmatter.lines() {
            let key = line
                .split_once(':')
                .map(|(key, _)| key.trim())
                .unwrap_or_default();
            for forbidden in [
                "imported_from",
                "source_format",
                "source_export",
                "source_path",
                "source_root",
                "source_dump",
                "conversion",
                "provenance",
                "notion_page_id",
                "durable_export_id",
                "generated_slug",
                "id_strategy",
                "creation_timestamp",
                "media_count",
                "raw_frontmatter",
            ] {
                assert_ne!(
                    key, forbidden,
                    "migration provenance entered Boris frontmatter in {}: {key}\n{frontmatter}",
                    file.relative
                );
            }
            assert!(
                !key.starts_with("x-cv-"),
                "Capture Vector provenance entered Boris frontmatter in {}: {key}",
                file.relative
            );
        }
        let report_format = format!("\"format\": \"boris-{}-migration-lab\"", case.mode);
        for forbidden in [
            report_format.as_str(),
            "\"run_id\"",
            "\"adoption\"",
            "\"source_export\"",
            "\"source_dump\"",
        ] {
            assert!(
                !body.contains(forbidden),
                "adoption provenance JSON entered page content in {}: {forbidden}",
                file.relative
            );
        }
    }
}

fn provenance_files(out: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for name in ["report.json", "redirects.json", "provenance_manifest.json"] {
        if out.join(name).is_file() {
            files.push(name.to_string());
        }
    }
    if let Ok(entries) = std::fs::read_dir(out) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with("_manifest.json") && name != "provenance_manifest.json" {
                files.push(name);
            }
        }
    }
    let provenance = out.join("provenance");
    if provenance.is_dir() {
        for relative in walk_files(&provenance) {
            files.push(format!("provenance/{}", slash(&relative)));
        }
    }
    files.sort();
    files.dedup();
    files
}

pub(crate) fn assert_adoption_sidecars(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    target_kind: &str,
    subfolder: Option<&str>,
) {
    let run_dir = root.join(store::DIR).join(&src.run_id);
    let expected = provenance_files(&src.out);
    assert_eq!(
        expected.as_slice(),
        case.provenance_files,
        "the pinned {} capture still carries its expected provenance shape",
        case.mode
    );
    for rel in &expected {
        assert_eq!(
            std::fs::read(run_dir.join(rel)).unwrap(),
            std::fs::read(src.out.join(rel)).unwrap(),
            "{rel} is byte-identical lab provenance under .cv/imports"
        );
    }
    assert!(
        !run_dir.join("inventory.json").exists(),
        "the inventory document remains run evidence, not copied adoption provenance"
    );
    assert!(run_dir.join(store::ADOPTION).is_file());
    assert!(
        !run_dir.join(store::PENDING).exists(),
        "a converged adoption retires its recovery journal"
    );

    let adoptions = store::scan_adoptions(root).unwrap();
    let record = adoptions
        .iter()
        .find(|record| record.run_id == src.run_id)
        .expect("the adoption sidecar is readable");
    assert_eq!(record.mode, case.mode);
    assert_eq!(record.target, target_kind);
    assert_eq!(
        record.content_subfolder.as_deref(),
        subfolder,
        "the sidecar records the exact target shape"
    );
    assert_eq!(
        record.inputs, src.record.inputs,
        "the sidecar preserves the validated input evidence"
    );
    assert_eq!(record.pages.len(), src.pages.len());
    for page in &src.pages {
        let want_path = match subfolder {
            Some(subfolder) => format!("{subfolder}/{}", page.path),
            None => page.path.clone(),
        };
        assert!(
            record
                .pages
                .iter()
                .any(|adopted| adopted.entity_id == page.entity_id && adopted.path == want_path),
            "adoption provenance links {} at {want_path}",
            page.entity_id
        );
    }

    let runs = store::scan(root).unwrap();
    let run = runs
        .iter()
        .find_map(|run| {
            run.record
                .as_ref()
                .ok()
                .filter(|record| record.run_id == src.run_id)
        })
        .expect("the target run record is readable");
    assert!(run.adopted.is_some(), "the run is marked adopted");

    for relative in walk_files(&landed_base(root, input, subfolder)) {
        let file_name = relative
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        for forbidden in [
            "report.json",
            "inventory.json",
            "redirects.json",
            "provenance_manifest.json",
            "media_manifest.json",
            store::ADOPTION,
            store::PENDING,
        ] {
            assert_ne!(
                file_name,
                forbidden,
                "provenance file {forbidden} landed in content at {}",
                relative.display()
            );
        }
        assert!(
            !relative
                .components()
                .any(|component| component.as_os_str() == "provenance"),
            "a provenance tree landed in content at {}",
            relative.display()
        );
    }
}

pub(crate) fn assert_validate_strictly_precedes_build(
    root: &Path,
    boris: &Path,
    boris_home: &Path,
    input: &str,
) {
    let mut config = EngineConfig::new(root);
    let mut locator = Locator::from_env(root);
    locator.env_override = Some(boris.to_path_buf());
    config.locator = locator;
    config.content_input = input.into();
    let engine = ProcessEngine::start(config).expect("fake boris passes the pinned gate");
    let scheduler = EngineScheduler::new(std::sync::Arc::new(engine), SeatPolicy::StopWatch);
    let argv_log = boris_home.join("argv.log");
    let before = std::fs::read_to_string(&argv_log)
        .unwrap_or_default()
        .lines()
        .count();

    let cancel = CancelToken::new();
    let run = |verb: Verb, sink: EventSink| {
        scheduler
            .run_reported(&verb, sink, &cancel)
            .map(|report| report.exit)
    };
    let sink = || Box::new(|_: cv_core::events::Envelope| {}) as EventSink;
    let (validate, build) =
        adopt::validate_then_build_with_input(&run, &sink, Some(input)).expect("gate runs");
    assert_eq!(validate, cv_core::engine::ExitClass::Ok);
    assert_eq!(build, Some(cv_core::engine::ExitClass::Ok));

    let argv = std::fs::read_to_string(&argv_log).unwrap();
    let lines: Vec<&str> = argv.lines().skip(before).collect();
    let validate_at = lines
        .iter()
        .position(|line| line.starts_with("validate"))
        .expect("validate ran");
    let build_at = lines
        .iter()
        .position(|line| line.starts_with("build"))
        .expect("build ran");
    assert_eq!(lines[validate_at], format!("validate --input {input}"));
    assert_eq!(lines[build_at], format!("build --input {input}"));
    assert!(
        validate_at < build_at,
        "validate strictly before build:\n{}",
        lines.join("\n")
    );
}

pub(crate) fn assert_no_adoption_sidecar_writes(root: &Path, run_id: &str) {
    let run_dir = root.join(store::DIR).join(run_id);
    for rel in [
        store::PENDING,
        store::ADOPTION,
        "report.json",
        "inventory.json",
        "redirects.json",
        "provenance_manifest.json",
        "media_manifest.json",
        "provenance",
    ] {
        assert!(
            !run_dir.join(rel).exists(),
            "zero-write refusal left {rel} at {}",
            run_dir.display()
        );
    }
}
