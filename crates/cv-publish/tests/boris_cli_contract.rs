//! Static drift gate for the Boris argv shapes cv-publish constructs.
//! This test never spawns a process; the black-box probe lives in cv-engine.

mod support;

use cv_core::engine::Verb;
use cv_core::id::StableId;
use cv_publish::adapters::COPY_TO_FOLDER;
use cv_publish::preflight::{profile_verbs, verbs};
use cv_publish::{Target, TargetConfig};

const CONTRACT_JSON: &str = include_str!("../../../fixtures/boris-cli-contract.json");
const SITE: &str = ".cv/publish/run-1/site";

fn contract_shape(id: &str) -> Vec<String> {
    let c: serde_json::Value =
        serde_json::from_str(CONTRACT_JSON).expect("boris CLI contract JSON parses");
    assert_eq!(c["format"], "cv-boris-cli-contract");
    assert_eq!(c["schema_version"], 1);
    c["shapes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("contract shape {id} missing"))["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

fn verb_argv(verb: &Verb) -> Vec<String> {
    let Verb::Custom { name, args } = verb else {
        panic!("cv-publish shapes are custom verbs: {verb:?}")
    };
    std::iter::once(name.clone())
        .chain(args.iter().cloned())
        .collect()
}

#[test]
fn preflight_shapes_match_checked_in_contract() {
    let cfg = TargetConfig::default_html(
        Target::StaticDist,
        "https://example.test/",
        COPY_TO_FOLDER,
        "deployed",
    );
    let run = StableId("run-1".into());
    let got = verbs(&cfg, &run).unwrap();
    let expected = [
        ("build", "publish.preflight.build"),
        ("validate", "publish.preflight.validate"),
        ("check", "publish.preflight.check"),
        ("proof-verify", "publish.preflight.proof-verify"),
        ("ir", "publish.preflight.ir"),
    ];
    assert_eq!(got.len(), expected.len());
    for ((step, verb), (want_step, id)) in got.iter().zip(expected) {
        assert_eq!(*step, want_step);
        assert_eq!(
            contract_shape(id),
            verb_argv(verb),
            "{id} drifted from the checked-in Boris CLI contract"
        );
    }
}

#[test]
fn profile_preflight_shapes_match_black_box_contract() {
    let run = StableId("run-1".into());
    let plan = cv_contracts::publication_plan::decode_publication_plan(
        &cv_fixtures::corpus(cv_fixtures::VERBS).file("happy/plan-html-dir/stdout.txt"),
    )
    .unwrap();
    let got = profile_verbs(&plan, &run).unwrap();
    let expected = [
        ("build", "profile.explicit-target-build"),
        ("validate", "profile.explicit-target-validate"),
        ("check", "profile.explicit-input-check"),
        ("proof-verify", "publish.preflight.proof-verify"),
        ("ir", "profile.explicit-input-ir"),
    ];
    assert_eq!(got.len(), expected.len());
    for ((step, verb), (want_step, id)) in got.iter().zip(expected) {
        assert_eq!(*step, want_step);
        assert_eq!(
            contract_shape(id),
            verb_argv(verb),
            "{id} drifted from the checked-in Boris CLI contract"
        );
    }
}

#[test]
fn unproven_or_unredirected_plan_shapes_fail_closed() {
    let run = StableId("run-1".into());
    let base: serde_json::Value = serde_json::from_slice(
        &cv_fixtures::corpus(cv_fixtures::VERBS).file("happy/plan-html-dir/stdout.txt"),
    )
    .unwrap();
    let decode = |mut value: serde_json::Value| {
        value["targets"][0]["output"] = serde_json::Value::String(SITE.into());
        cv_contracts::publication_plan::decode_publication_plan(
            serde_json::to_string(&value).unwrap().as_bytes(),
        )
        .unwrap()
    };

    let mut sitemap = base.clone();
    sitemap["targets"][0]["projections"]["sitemap"] = serde_json::json!({"path":"sitemap.xml"});
    let err = profile_verbs(&decode(sitemap), &run).unwrap_err();
    assert!(err.to_string().contains("target projections"), "{err}");

    let mut unchanged = decode(base);
    unchanged.targets[0].output = "dist".into();
    let err = profile_verbs(&unchanged, &run).unwrap_err();
    assert!(err.to_string().contains("private run site"), "{err}");
}
