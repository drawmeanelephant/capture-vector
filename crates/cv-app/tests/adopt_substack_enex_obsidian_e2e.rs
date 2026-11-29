//! Substack, ENEX, and Obsidian migration adoption proofs over the pinned
//! captured lab runs. Every import is a real `run_lab` process execution
//! whose fake lab replays only manifest-checked capture bytes; adoption and
//! the validate/build gate use the production engine seams. Substack and
//! ENEX run their inventory companions before the emitter, while Obsidian
//! exercises the direct-emit `--vault` input shape.

#![cfg(unix)]

mod common;
#[path = "adopt_substack_enex_obsidian_e2e/harness.rs"]
mod harness;
#[path = "adopt_substack_enex_obsidian_e2e/proofs.rs"]
mod proofs;

use harness::{ENEX, OBSIDIAN, SUBSTACK};
use proofs::{
    prove_existing_workspace_end_to_end, prove_id_collision_refuses_before_any_write,
    prove_inventory_run_refuses_adoption_without_writes, prove_new_workspace_end_to_end,
    prove_path_collision_refuses_before_any_write,
    prove_unfinished_run_refuses_adoption_without_writes,
};

#[test]
fn a_substack_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&SUBSTACK, "substack-new-e2e");
}

#[test]
fn a_substack_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&SUBSTACK, "substack-existing-e2e");
}

#[test]
fn a_substack_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&SUBSTACK, "substack-path-collision");
}

#[test]
fn a_substack_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&SUBSTACK, "substack-id-collision");
}

#[test]
fn an_unfinished_substack_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&SUBSTACK, "substack-unfinished");
}

#[test]
fn a_substack_inventory_run_refuses_adoption_without_writes() {
    prove_inventory_run_refuses_adoption_without_writes(&SUBSTACK, "substack-inventory-only");
}

#[test]
fn an_enex_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&ENEX, "enex-new-e2e");
}

#[test]
fn an_enex_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&ENEX, "enex-existing-e2e");
}

#[test]
fn an_enex_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&ENEX, "enex-path-collision");
}

#[test]
fn an_enex_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&ENEX, "enex-id-collision");
}

#[test]
fn an_unfinished_enex_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&ENEX, "enex-unfinished");
}

#[test]
fn an_enex_inventory_run_refuses_adoption_without_writes() {
    prove_inventory_run_refuses_adoption_without_writes(&ENEX, "enex-inventory-only");
}

#[test]
fn an_obsidian_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&OBSIDIAN, "obsidian-new-e2e");
}

#[test]
fn an_obsidian_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&OBSIDIAN, "obsidian-existing-e2e");
}

#[test]
fn an_obsidian_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&OBSIDIAN, "obsidian-path-collision");
}

#[test]
fn an_obsidian_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&OBSIDIAN, "obsidian-id-collision");
}

#[test]
fn an_unfinished_obsidian_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&OBSIDIAN, "obsidian-unfinished");
}
