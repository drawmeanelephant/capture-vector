//! Linux keycaps in an isolated process: the platform pin is first-wins.

const PLATFORM: Option<rune::KeyPlatform> = Some(rune::KeyPlatform::Linux);
const MAC: bool = false;

#[path = "support/keycaps.rs"]
mod keycaps;
