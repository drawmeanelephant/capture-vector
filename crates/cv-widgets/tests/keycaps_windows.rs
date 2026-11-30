//! Windows keycaps need their own process, separate from the Linux pin.

const PLATFORM: Option<rune::KeyPlatform> = Some(rune::KeyPlatform::Windows);
const MAC: bool = false;

#[path = "support/keycaps.rs"]
mod keycaps;
