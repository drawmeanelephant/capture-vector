//! Instagram and Notion migration adoption proofs over the pinned captured
//! lab runs, together with executable evidence for why the Astro, ATProto,
//! and Tinderbox captures remain unregistered evidence. Every import is a
//! real `run_lab` process execution whose fake lab replays only
//! manifest-checked capture bytes; adoption and the validate/build gate use
//! the production engine seams. Instagram exercises `--dump` and Notion
//! exercises `--export`; neither has an inventory companion at the pinned lab.

#![cfg(unix)]

#[path = "adopt_instagram_notion_e2e/assertions.rs"]
mod assertions;
#[path = "adopt_instagram_notion_e2e/assessments.rs"]
mod assessments;
#[path = "adopt_instagram_notion_e2e/cases.rs"]
mod cases;
mod common;
#[path = "adopt_instagram_notion_e2e/harness.rs"]
mod harness;
#[path = "adopt_instagram_notion_e2e/proofs.rs"]
mod proofs;

use assessments::{
    prove_astro_scan_capture_is_not_adoptable, prove_atproto_capture_lacks_page_output_authority,
    prove_tinderbox_capture_lacks_page_output_authority,
};
use cases::{INSTAGRAM, NOTION};
use proofs::{
    prove_existing_workspace_end_to_end, prove_id_collision_refuses_before_any_write,
    prove_new_workspace_end_to_end, prove_path_collision_refuses_before_any_write,
    prove_unfinished_run_refuses_adoption_without_writes,
};

#[test]
fn an_instagram_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&INSTAGRAM, "instagram-new-e2e");
}

#[test]
fn an_instagram_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&INSTAGRAM, "instagram-existing-e2e");
}

#[test]
fn an_instagram_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&INSTAGRAM, "instagram-path-collision");
}

#[test]
fn an_instagram_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&INSTAGRAM, "instagram-id-collision");
}

#[test]
fn an_unfinished_instagram_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&INSTAGRAM, "instagram-unfinished");
}

#[test]
fn a_notion_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&NOTION, "notion-new-e2e");
}

#[test]
fn a_notion_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&NOTION, "notion-existing-e2e");
}

#[test]
fn a_notion_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&NOTION, "notion-path-collision");
}

#[test]
fn a_notion_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&NOTION, "notion-id-collision");
}

#[test]
fn an_unfinished_notion_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&NOTION, "notion-unfinished");
}

#[test]
fn an_astro_scan_capture_has_no_content_to_adopt_and_stays_unregistered() {
    prove_astro_scan_capture_is_not_adoptable("astro-scan-only-assessment");
}

#[test]
fn an_atproto_capture_has_no_page_output_authority_and_stays_unregistered() {
    prove_atproto_capture_lacks_page_output_authority("atproto-output-authority-assessment");
}

#[test]
fn a_tinderbox_capture_has_no_page_output_authority_and_stays_unregistered() {
    prove_tinderbox_capture_lacks_page_output_authority("tinderbox-output-authority-assessment");
}
