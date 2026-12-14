//! L7 editor surface: one window per buffer. The model is
//! `cv_ui_editor`; this module only renders it and routes input back.
//!
//! Layout: header (path, dirty, save status) · frontmatter form · gutter +
//! plain body editor (wikilink decorations + completion) · Problems rail ·
//! draft sketch (`rune_kit::Markdown`, labelled advisory — never a site
//! preview; Boris output in the user's browser is authoritative).

pub mod host;
pub mod parity;
mod view;

use cv_core::engine::WriteOutcome;
use cv_model::theme::Theme;
use cv_model::windows::WindowId;
use cv_ui_editor::completion::{self, WikilinkContext};
use cv_ui_editor::frontmatter::{self, SCHEMA};
use cv_ui_editor::problems::Problem;
use cv_ui_editor::save::{ContentWriter, SaveStatus, SaveTicket, save_blocking};
use cv_ui_editor::sketch::Sketch;
use cv_ui_editor::{BufferId, EditorSession};
use rune::{Env, Key, KeyEvent, Runtime, TextEdit, Tx};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

pub use view::view;

/// `cv_model::windows::Companion::module` for editor companions; the
/// companion's `key` is the buffer's repo-relative path.
pub const MODULE: &str = "editor";

/// Rich-layer gate (see `crates/cv-ui-editor/RICH-PROBE.md`): decorations
/// over the plain field plus wikilink completion. `TextEdit::rich` (marks /
/// HTML) stays off — it would hide Markdown syntax the author must edit.
pub const DECORATIONS: bool = true;

type SaveRx = mpsc::Receiver<cv_core::Result<WriteOutcome>>;

/// Why an editor window has no page to edit. Shown in its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorError {
    /// The window's buffer is not open in its session.
    BufferClosed(BufferId),
    /// A native editor window started with no editor queued for it.
    NotQueued,
}

impl std::fmt::Display for EditorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BufferClosed(_) => {
                f.write_str("This page is no longer open for editing. Close this window and open the page again.")
            }
            Self::NotQueued => {
                f.write_str("This editor window has no page. Close it and open the page again.")
            }
        }
    }
}

impl std::error::Error for EditorError {}

/// Closing a window over unsaved edits. A title-bar close cannot be
/// vetoed, so the host reopens the window in `Confirm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Closing {
    #[default]
    Open,
    /// Asking: save and close, discard and close, or keep editing.
    /// `stuck`: discard failed (the saved text left undo history).
    Confirm { stuck: bool },
    /// Saving; the window closes once the save lands clean.
    SaveThenClose,
}

/// The advisory sketch lags typing by this long. It is advisory evidence,
/// never the authoritative render, so coalescing keystrokes is deliberate.
const SKETCH_DEBOUNCE: f64 = 0.35;

/// Explicit timer state for the advisory sketch. A timed refresh carries
/// the buffer revision it is waiting for; an old wake cannot fire a newer edit.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SketchRefresh {
    Current,
    Debouncing { revision: u64, due: f64 },
}

pub struct EditorWindow {
    pub id: WindowId,
    pub session: Rc<RefCell<EditorSession>>,
    pub buffer: BufferId,
    pub theme: Theme,
    pub body: TextEdit,
    /// One field per `frontmatter::SCHEMA` key, in schema order.
    pub fields: Vec<TextEdit>,
    pub decorations: bool,
    pub writer: Option<Arc<dyn ContentWriter>>,
    pub sketch: Sketch,
    /// Visible sketch content generation. Buffer revisions can move when
    /// frontmatter changes leave the extracted body byte-identical; this
    /// version moves only when the sketch's source does.
    sketch_version: u64,
    sketch_refresh: SketchRefresh,
    /// Window-local frontmatter disclosure. Visual only: field edits and
    /// dirty state live in the buffer/session, not in this toggle.
    pub form_open: bool,
    pub closing: Closing,
    /// `closing` as last drawn: a host-side change needs a rebuild.
    drawn_closing: Closing,
    pending: Option<(SaveTicket, SaveRx)>,
    /// Deferred problem-jump focus. The selection commits first; focusing on
    /// a later frame makes the caret reveal use that committed layout.
    jump_focus_at: Option<f64>,
    /// Body bytes to lay out eagerly for the last problem jump.
    jump_line: Option<std::ops::Range<usize>>,
    seen: (u64, u64),
    fault: Option<EditorError>,
}

impl EditorWindow {
    pub fn new(
        id: WindowId,
        session: Rc<RefCell<EditorSession>>,
        buffer: BufferId,
        theme: Theme,
    ) -> Self {
        let sketch = {
            let s = session.borrow();
            match s.get(buffer) {
                Some(e) => Sketch::of(&e.buffer),
                None => Sketch {
                    revision: 0,
                    source: String::new(),
                },
            }
        };
        let mut w = Self {
            id,
            session,
            buffer,
            theme,
            body: TextEdit::new(""),
            fields: SCHEMA.iter().map(|_| TextEdit::new("")).collect(),
            decorations: DECORATIONS,
            writer: None,
            sketch,
            sketch_version: 0,
            sketch_refresh: SketchRefresh::Current,
            form_open: true,
            closing: Closing::Open,
            drawn_closing: Closing::Open,
            pending: None,
            jump_focus_at: None,
            jump_line: None,
            seen: (u64::MAX, u64::MAX),
            fault: None,
        };
        w.refresh();
        w
    }

    /// Why this window has no page to edit, if it has none.
    pub fn error(&self) -> Option<EditorError> {
        self.fault.or_else(|| {
            self.session
                .borrow()
                .get(self.buffer)
                .is_none()
                .then_some(EditorError::BufferClosed(self.buffer))
        })
    }

    pub fn with_writer(mut self, writer: Arc<dyn ContentWriter>) -> Self {
        self.writer = Some(writer);
        self
    }

    fn text(&self) -> String {
        self.session
            .borrow()
            .get(self.buffer)
            .map(|e| e.buffer.text())
            .unwrap_or_default()
    }

    pub fn is_dirty(&self) -> bool {
        self.session.borrow().is_dirty(self.buffer)
    }

    pub fn can_undo(&self) -> bool {
        self.session
            .borrow()
            .get(self.buffer)
            .is_some_and(|e| e.buffer.can_undo())
    }

    pub fn can_redo(&self) -> bool {
        self.session
            .borrow()
            .get(self.buffer)
            .is_some_and(|e| e.buffer.can_redo())
    }

    pub fn save_status(&self) -> SaveStatus {
        self.session
            .borrow()
            .get(self.buffer)
            .map(|e| e.save.clone())
            .unwrap_or(SaveStatus::Idle)
    }

    pub fn problems(&self) -> Vec<Problem> {
        let s = self.session.borrow();
        s.get(self.buffer)
            .map(|e| e.problems.rail(&e.buffer))
            .unwrap_or_default()
    }

    fn body_offset(&self) -> usize {
        frontmatter::read(&self.text()).body_offset
    }

    fn stamp(&self) -> (u64, u64) {
        let s = self.session.borrow();
        (
            s.generation(),
            s.get(self.buffer).map(|e| e.buffer.revision()).unwrap_or(0),
        )
    }

    /// Re-read the session if it changed outside this window (a build
    /// landed, another window edited the same buffer); true when it did.
    /// Text widgets follow immediately, while revision-driven sketch work
    /// joins the same typing debounce in every window over the buffer.
    fn sync(&mut self, tx: &mut Tx) -> bool {
        let before = self.seen;
        let after = self.stamp();
        if after == before {
            return false;
        }
        self.sync_widgets();
        if before.1 != after.1 {
            self.debounce_sketch(after.1, tx);
        }
        true
    }

    /// Push buffer text into the widgets (after undo, form edits, reloads).
    pub fn refresh(&mut self) {
        self.sync_widgets();
        self.refresh_sketch();
    }

    /// Push buffer text into the form and body widgets without touching the
    /// advisory sketch. Typing uses this cheap half; the sketch has its own
    /// explicit debounce state.
    fn sync_widgets(&mut self) {
        self.jump_line = None;
        self.seen = self.stamp();
        let text = self.text();
        let form = frontmatter::read(&text);
        let body = &text[form.body_offset..];
        if self.body.text != body {
            let caret = self.body.range().1;
            self.body.text = body.to_string();
            self.body.set_caret(caret.min(body.len()));
        }
        for (spec, edit) in SCHEMA.iter().zip(self.fields.iter_mut()) {
            let v = form.field(spec.key).map(|f| f.value.as_str()).unwrap_or("");
            // `read` trims; keep the field's own edge whitespace while typing.
            if edit.text.trim_matches([' ', '\t']) != v {
                edit.text = v.to_string();
                edit.set_caret(v.len());
            }
        }
    }

    /// Snapshot the current body for the advisory sketch; true when its
    /// source changed. Frontmatter edits advance the buffer revision without
    /// necessarily changing the extracted body; those revisions are marked as
    /// seen without invalidating the visible sketch.
    fn refresh_sketch(&mut self) -> bool {
        let s = self.session.borrow();
        let Some(e) = s.get(self.buffer) else {
            self.sketch_refresh = SketchRefresh::Current;
            return false;
        };
        if e.buffer.revision() == self.sketch.revision {
            self.sketch_refresh = SketchRefresh::Current;
            return false;
        }
        let next = Sketch::of(&e.buffer);
        if next.source == self.sketch.source {
            self.sketch.revision = next.revision;
            self.sketch_refresh = SketchRefresh::Current;
            return false;
        }
        self.sketch = next;
        self.sketch_version += 1;
        self.sketch_refresh = SketchRefresh::Current;
        true
    }

    /// Defer advisory sketch work for buffer `revision` until typing pauses.
    fn debounce_sketch(&mut self, revision: u64, tx: &mut Tx) {
        if revision == self.sketch.revision {
            return;
        }
        let due = tx.clock() + SKETCH_DEBOUNCE;
        self.sketch_refresh = SketchRefresh::Debouncing { revision, due };
        tx.wake_at(due);
    }

    /// Fold the body field into the session buffer. Returns the buffer's new revision.
    fn fold_body(&mut self) -> Option<u64> {
        let text = self.text();
        let form = frontmatter::read(&text);
        let mut next = text[..form.body_offset].to_string();
        if !self.body.text.is_empty() {
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            // A fence at end of file needs its line ending, and an unclosed
            // block its closing fence, or the typed body would vanish into it.
            if !next.is_empty() && !next.ends_with('\n') {
                next.push_str(nl);
            }
            if form
                .notes
                .iter()
                .any(|n| matches!(n, frontmatter::Note::Unclosed))
            {
                next.push_str("---");
                next.push_str(nl);
            }
        }
        next.push_str(&self.body.text);
        let mut s = self.session.borrow_mut();
        let e = s.get_mut(self.buffer)?;
        let _ = e.buffer.set_text(&next);
        Some(e.buffer.revision())
    }

    /// Fold the body field back into the buffer for a programmatic edit.
    /// Programmatic scenes and tests refresh the advisory sketch immediately;
    /// the typing path uses `body_typed` so sustained input coalesces instead.
    pub fn body_changed(&mut self) {
        self.fold_body();
        self.refresh();
    }

    /// Fold one typing edit back into the buffer and debounce the advisory sketch.
    fn body_typed(&mut self, tx: &mut Tx) {
        let Some(revision) = self.fold_body() else {
            return;
        };
        self.sync_widgets();
        self.debounce_sketch(revision, tx);
    }

    /// Timer event for the advisory sketch. Rearming is explicit: an older
    /// wake can arrive after a newer keystroke, so the state, not the wake
    /// itself, decides whether the refresh is due.
    fn poll_sketch(&mut self, now: f64, tx: &mut Tx) -> bool {
        let SketchRefresh::Debouncing { revision, due } = self.sketch_refresh else {
            return false;
        };
        if revision == self.sketch.revision {
            self.sketch_refresh = SketchRefresh::Current;
            return false;
        }
        if now < due {
            tx.wake_at(due);
            return false;
        }
        self.refresh_sketch()
    }

    /// Collapse or expand the frontmatter form. This is window-local visual
    /// state only; field contents and the buffer's dirty/undo state are untouched.
    pub fn toggle_form(&mut self) {
        self.form_open = !self.form_open;
    }

    fn field_changed(&mut self, i: usize, tx: &mut Tx) {
        let (Some(spec), Some(edit)) = (SCHEMA.get(i), self.fields.get(i)) else {
            return;
        };
        let value = edit.text.clone();
        let revision = self
            .session
            .borrow_mut()
            .get_mut(self.buffer)
            .and_then(|e| {
                frontmatter::set_field(&mut e.buffer, spec.key, &value)
                    .ok()
                    .map(|_| e.buffer.revision())
            });
        self.sync_widgets();
        if let Some(revision) = revision {
            self.debounce_sketch(revision, tx);
        }
    }

    pub fn undo(&mut self) -> bool {
        let done = self
            .session
            .borrow_mut()
            .get_mut(self.buffer)
            .is_some_and(|e| e.buffer.undo());
        self.refresh();
        done
    }

    pub fn redo(&mut self) -> bool {
        let done = self
            .session
            .borrow_mut()
            .get_mut(self.buffer)
            .is_some_and(|e| e.buffer.redo());
        self.refresh();
        done
    }

    /// Undo back to what disk holds, then close.
    pub fn discard_and_close(&mut self, tx: &mut Tx) {
        let reverted = self
            .session
            .borrow_mut()
            .get_mut(self.buffer)
            .is_some_and(|e| e.buffer.revert_to_saved());
        self.refresh();
        if reverted {
            self.closing = Closing::Open;
            tx.close_window();
        } else {
            self.closing = Closing::Confirm { stuck: true };
        }
    }

    pub fn save_and_close(&mut self, tx: &mut Tx) {
        self.save();
        self.closing = Closing::SaveThenClose;
        self.step_close(tx);
    }

    /// Close once a save-to-close landed clean; ask again if it did not.
    fn step_close(&mut self, tx: &mut Tx) {
        if self.closing != Closing::SaveThenClose || self.pending.is_some() {
            return;
        }
        if self.is_dirty() {
            self.closing = Closing::Confirm { stuck: false };
        } else {
            self.closing = Closing::Open;
            tx.close_window();
        }
    }

    /// Start a save on a worker thread (never on the UI thread).
    pub fn save(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let Some(ticket) = self.session.borrow_mut().begin_save(self.buffer) else {
            return;
        };
        let Some(writer) = self.writer.clone() else {
            let err = Err(cv_core::Error::Other(
                "no content writer for this buffer".into(),
            ));
            self.session
                .borrow_mut()
                .finish_save(self.buffer, &ticket, err);
            return;
        };
        let (tx, rx) = mpsc::channel();
        let t = ticket.clone();
        std::thread::spawn(move || {
            let _ = tx.send(save_blocking(writer.as_ref(), &t));
            host::wake();
        });
        self.pending = Some((ticket, rx));
    }

    /// Fold a finished save back; true when visible state changed.
    pub fn poll_save(&mut self) -> bool {
        let Some((ticket, rx)) = &self.pending else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(cv_core::Error::Other("save worker vanished".into()))
            }
        };
        let ticket = ticket.clone();
        self.pending = None;
        self.session
            .borrow_mut()
            .finish_save(self.buffer, &ticket, result);
        true
    }

    /// Block until an in-flight save lands (tests and quit paths).
    pub fn wait_save(&mut self) {
        if let Some((ticket, rx)) = self.pending.take() {
            let r = rx
                .recv()
                .unwrap_or_else(|_| Err(cv_core::Error::Other("save worker vanished".into())));
            self.session
                .borrow_mut()
                .finish_save(self.buffer, &ticket, r);
        }
    }

    /// Defer focus after a problem jump so focus gain is a real caret reveal.
    pub fn focus_jump(&mut self, now: f64, tx: &mut Tx) {
        self.jump_focus_at = Some(now + 0.001);
        tx.wake_at(now + 0.001);
    }

    /// Move the caret to problem `i`'s target (fresh problems only).
    pub fn jump(&mut self, i: usize) -> bool {
        let Some(target) = self.problems().get(i).and_then(|p| p.target.clone()) else {
            return false;
        };
        let off = self.body_offset();
        if target.start < off {
            return false;
        }
        self.body.anchor = target.start - off;
        self.body.focus = target.end - off;
        let line = self
            .body
            .line_range(self.body.line_of_byte(self.body.focus));
        self.jump_line = (!line.is_empty()).then_some(line);
        true
    }

    /// The open `[[…` at the body caret, in full-buffer coordinates.
    pub fn wikilink(&self) -> Option<WikilinkContext> {
        let off = self.body_offset();
        let mut ctx = completion::wikilink_context(&self.body.text, self.body.range().1)?;
        ctx.range = ctx.range.start + off..ctx.range.end + off;
        Some(ctx)
    }

    /// `(id, title)` candidates for the open wikilink.
    pub fn completions(&self) -> Vec<(String, String)> {
        let Some(ctx) = self.wikilink() else {
            return Vec::new();
        };
        let s = self.session.borrow();
        let Some(idx) = s.completion.as_ref() else {
            return Vec::new();
        };
        idx.complete(&ctx.prefix)
            .into_iter()
            .map(|e| (e.id.clone(), e.title.clone().unwrap_or_default()))
            .collect()
    }

    pub fn accept_completion(&mut self, n: usize) -> bool {
        let (Some(ctx), Some((id, _))) = (self.wikilink(), self.completions().into_iter().nth(n))
        else {
            return false;
        };
        let caret = self
            .session
            .borrow_mut()
            .get_mut(self.buffer)
            .and_then(|e| completion::accept(&mut e.buffer, &ctx, &id).ok());
        self.refresh();
        if let Some(c) = caret {
            let off = self.body_offset();
            self.body.set_caret(c.saturating_sub(off));
        }
        true
    }

    /// Editor shortcuts; true when handled.
    pub fn key(&mut self, ev: &KeyEvent) -> bool {
        match (&ev.key, ev.mods.shift) {
            (Key::Command('z'), false) => self.undo(),
            (Key::Command('z'), true) | (Key::Command('y'), _) => self.redo(),
            (Key::Command('s'), _) => {
                self.save();
                true
            }
            (Key::Tab, false) if !self.completions().is_empty() => self.accept_completion(0),
            _ => false,
        }
    }
}

pub fn on_key(s: &mut EditorWindow, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::dialog::close_control_key(s, ev, tx) {
        return true;
    }
    s.key(ev)
}

pub fn poll(s: &mut EditorWindow, t: f64, tx: &mut Tx) -> bool {
    let mut focus_jump = false;
    if s.jump_focus_at.is_some_and(|due| t >= due) {
        s.jump_focus_at = None;
        tx.focus("editor-body", false);
        focus_jump = true;
    }
    let saved = s.poll_save();
    let synced = s.sync(tx);
    let sketched = s.poll_sketch(t, tx);
    s.step_close(tx);
    let prompt = std::mem::replace(&mut s.drawn_closing, s.closing) != s.closing;
    focus_jump || synced || saved || sketched || prompt
}

pub const SIZE: (f32, f32) = (1100.0, 760.0);

/// A named editor state for headless runs; it replaces the blank window.
pub type Scene = (&'static str, fn(&mut EditorWindow));

/// One headless editor window staged by `scenes` (rune's `--scene`,
/// `--tree` and `--snap` flags), so the PNG gate covers this window too.
pub fn run_scenes(scenes: &'static [Scene]) {
    crate::keys::pin_keycaps(rune::KeyPlatform::Mac);
    rune::App::new(rune::AppSpec {
        fonts: crate::fonts::FONTS,
        families: crate::fonts::FAMILIES,
        scenes,
        poll: Some(poll),
        on_key: Some(on_key),
        ..rune::AppSpec::new("Capture Vector — editor", SIZE, scene_init, view)
    })
    .run();
}

fn scene_init() -> EditorWindow {
    EditorWindow::new(
        WindowId(1),
        Rc::new(RefCell::new(EditorSession::new())),
        BufferId(0),
        Theme::dark(),
    )
}

/// Headless runtime over one editor window (goldens, scripted sessions).
pub fn runtime(w: EditorWindow) -> Runtime<EditorWindow> {
    let env = Env {
        system_dark: w.theme.mode == cv_model::theme::Mode::Dark,
        scale: 1.0,
    };
    crate::keys::pin_keycaps(rune::KeyPlatform::Mac);
    let mut rt = Runtime::with_text(w, view, SIZE, env, crate::fonts::text_system());
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}
