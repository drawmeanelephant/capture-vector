//! Ghost, MkDocs, and Mastodon migration adoption proofs over the pinned
//! captured lab runs. Every import is a real `run_lab` process execution
//! whose fake lab replays only manifest-checked capture bytes; adoption and
//! the validate/build gate use the production engine seams. All three modes
//! run their inventory companions before the emitter over `--root` inputs.

#![cfg(unix)]

mod common;
#[path = "adopt_ghost_mkdocs_mastodon_e2e/harness.rs"]
mod harness;
#[path = "adopt_ghost_mkdocs_mastodon_e2e/proofs.rs"]
mod proofs;

use harness::{GHOST, MASTODON, MKDOCS};
use proofs::{
    prove_existing_workspace_end_to_end, prove_id_collision_refuses_before_any_write,
    prove_inventory_run_refuses_adoption_without_writes, prove_new_workspace_end_to_end,
    prove_path_collision_refuses_before_any_write,
    prove_unfinished_run_refuses_adoption_without_writes,
};

#[test]
fn a_ghost_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&GHOST, "ghost-new-e2e");
}

#[test]
fn a_ghost_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&GHOST, "ghost-existing-e2e");
}

#[test]
fn a_ghost_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&GHOST, "ghost-path-collision");
}

#[test]
fn a_ghost_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&GHOST, "ghost-id-collision");
}

#[test]
fn an_unfinished_ghost_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&GHOST, "ghost-unfinished");
}

#[test]
fn a_ghost_inventory_run_refuses_adoption_without_writes() {
    prove_inventory_run_refuses_adoption_without_writes(&GHOST, "ghost-inventory-only");
}

#[test]
fn a_mkdocs_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&MKDOCS, "mkdocs-new-e2e");
}

#[test]
fn a_mkdocs_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&MKDOCS, "mkdocs-existing-e2e");
}

#[test]
fn a_mkdocs_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&MKDOCS, "mkdocs-path-collision");
}

#[test]
fn a_mkdocs_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&MKDOCS, "mkdocs-id-collision");
}

#[test]
fn an_unfinished_mkdocs_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&MKDOCS, "mkdocs-unfinished");
}

#[test]
fn a_mkdocs_inventory_run_refuses_adoption_without_writes() {
    prove_inventory_run_refuses_adoption_without_writes(&MKDOCS, "mkdocs-inventory-only");
}

#[test]
fn a_mastodon_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&MASTODON, "mastodon-new-e2e");
}

#[test]
fn a_mastodon_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&MASTODON, "mastodon-existing-e2e");
}

#[test]
fn a_mastodon_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&MASTODON, "mastodon-path-collision");
}

#[test]
fn a_mastodon_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&MASTODON, "mastodon-id-collision");
}

#[test]
fn an_unfinished_mastodon_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&MASTODON, "mastodon-unfinished");
}

#[test]
fn a_mastodon_inventory_run_refuses_adoption_without_writes() {
    prove_inventory_run_refuses_adoption_without_writes(&MASTODON, "mastodon-inventory-only");
}
