//! rune key events → toolkit-neutral `cv_model::workbench::KeyPress`, and
//! display chords → keycaps.

use cv_model::workbench::{KeyInput, KeyPress, Modifiers};
use rune::{Chord, Key, KeyEvent, KeyPlatform};
use std::sync::OnceLock;

/// Preserve the modifier detail Rune carries. `cmd` is the platform
/// primary abstracted over its physical key; synthetic events may set only
/// `cmd`, so normalize that bare form onto the platform's physical primary.
pub fn modifiers(mods: rune::Mods) -> Modifiers {
    let mut out = Modifiers {
        shift: mods.shift,
        alt: mods.alt,
        ctrl: mods.ctrl,
        logo: mods.logo,
        ..Modifiers::default()
    };
    if mods.cmd && !out.primary_held() {
        out.set_primary(true);
    }
    out
}

pub fn map(ev: &KeyEvent) -> Option<KeyPress> {
    let key = match &ev.key {
        Key::Command(c) => KeyInput::Command(c.to_ascii_lowercase()),
        Key::Text(t) if ev.mods.cmd => KeyInput::Command(t.chars().next()?.to_ascii_lowercase()),
        Key::Text(t) => {
            let mut cs = t.chars();
            let c = cs.next()?;
            if cs.next().is_some() {
                return None;
            }
            KeyInput::Char(c)
        }
        Key::Up => KeyInput::Up,
        Key::Down => KeyInput::Down,
        Key::Left => KeyInput::Left,
        Key::Right => KeyInput::Right,
        Key::Enter => KeyInput::Enter,
        Key::Escape => KeyInput::Escape,
        Key::Backspace => KeyInput::Backspace,
        Key::Tab => KeyInput::Tab,
        _ => return None,
    };
    let mut mods = modifiers(ev.mods);
    if matches!(key, KeyInput::Command(_)) {
        mods.set_primary(true);
    }
    Some(KeyPress {
        key,
        modifiers: mods,
    })
}

/// The platform whose keycaps the shell draws. Headless runs pin macOS so
/// tree goldens and PNGs match on every OS, as they pin its titlebar.
static KEYCAPS: OnceLock<KeyPlatform> = OnceLock::new();

pub fn pin_keycaps(platform: KeyPlatform) {
    let _ = KEYCAPS.set(platform);
}

/// A display chord such as `"mod+shift+o"` as keycaps ("⇧", "⌘", "O" on
/// macOS); `None` when Rune cannot read it.
pub fn keycaps(chord: &str) -> Option<Vec<String>> {
    Chord::parse(chord).ok().map(|c| c.keycaps_on(platform()))
}

/// The same chord as one label: "⇧⌘Z" on macOS, "Ctrl+Shift+Z" elsewhere.
pub fn chord_label(chord: &str) -> Option<String> {
    Chord::parse(chord).ok().map(|c| c.label_on(platform()))
}

fn platform() -> KeyPlatform {
    KEYCAPS.get().copied().unwrap_or_else(KeyPlatform::current)
}
/// Parse a script token: `"mod+k"`, `"down"`, `"enter"`, `"esc"`, `"tab"`,
/// `"shift+tab"`, `"space"`, `"f6"` (through `"f24"`), `"bksp"`, or literal
/// text (`"text:replay"`).
pub fn parse(token: &str) -> Vec<KeyEvent> {
    use rune::Mods;
    let ev = |key, mods| KeyEvent { key, mods };
    let none = Mods::default();
    if let Some(t) = token.strip_prefix("text:") {
        return t
            .chars()
            .map(|c| ev(Key::Text(c.to_string()), none))
            .collect();
    }
    let (mods, name) = match token.split_once('+') {
        Some(("mod", n)) => (Mods { cmd: true, ..none }, n),
        Some(("shift", n)) => (
            Mods {
                shift: true,
                ..none
            },
            n,
        ),
        _ => (none, token),
    };
    let key = match name {
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "enter" => Key::Enter,
        "esc" => Key::Escape,
        "tab" => Key::Tab,
        "space" => Key::Text(" ".into()),
        "bksp" => Key::Backspace,
        "home" => Key::Home,
        "end" => Key::End,
        n if function_key(n).is_some() => Key::Function(function_key(n).unwrap_or(1)),
        n if mods.cmd && n.chars().count() == 1 => Key::Command(n.chars().next().unwrap_or(' ')),
        n => Key::Text(n.into()),
    };
    vec![ev(key, mods)]
}

fn function_key(name: &str) -> Option<u8> {
    let n: u8 = name.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then_some(n)
}
