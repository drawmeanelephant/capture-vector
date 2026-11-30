//! No pin: exercise the live renderer's build-target fallback on each CI OS.

const PLATFORM: Option<rune::KeyPlatform> = None;
const MAC: bool = cfg!(target_os = "macos");

#[path = "support/keycaps.rs"]
mod keycaps;
