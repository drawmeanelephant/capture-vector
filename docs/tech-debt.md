# Tech-debt ledger

This is the single place to record deliberate shortcuts. Code markers must
link to an issue, and `scripts/check-todos.sh` rejects a bare
`TODO`/`FIXME`/`HACK`/`XXX` in source.

Marker format:

```rust
// TODO(#123): replace the fixture replay with the process engine.
```

Ledger format: one row per item, reviewed when the linked issue closes.

| Item | Area | Why it is deferred | Tracking |
|---|---|---|---|
| Windows native UI evidence is narrow | UI | #90 records one Windows Server 2022 WARP VM pass: 77/77 headless captures exited 0, native replay and a hands-on editor session completed, but the archives were never uploaded and are lost. #420 adds a reproducible Windows evidence collector and CI/manual runbook, but a completed artifact must still be linked before it can be cited; even then the artifact will be environment-specific. Hardware-GPU, physical-machine, IME, OS-input-path, dirty-close edge, and broader multi-window behavior remain unproven | issue #26, issue #90, issue #420 |
| Linux native UI evidence is narrow | UI | Multi-window and ibus/anthy IME passed on one real X11 desktop (#40, #41), and #90 now has public Ubuntu 22.04 X11/llvmpipe archives for the scene/size/interact matrix. That #90 evidence is one narrow VM environment with mixed-commit provenance (no production-src changes across the range); every trace frame missed 16.7 ms on llvmpipe, so it is smoke evidence, not a performance verdict. PR #210 migration adoption still has only an operator-reported scripted run with a final-state screenshot. CI has no Linux desktop runner, and Wayland, hardware GPUs, distribution differences, native portal dialogs, and physical-machine behavior remain unproven | issue #26, issue #90 |
| IME and rich-text parity | UI | Windows IME is unproven. macOS has US dead keys only, with Japanese conversion and candidate placement unproven. No typed `TextEdit::rich` probe exists | issue #26 |
| PNG goldens canonical only on Lavapipe | Testing | Other rasterizers differ by font hinting and rounding; `rune-ref` is not a drop-in | `fixtures/ui/golden/README.md` |
| `Store::query` lacks a production consumer | Storage | `cv_store::docs::DiskStore` (issue #272) is the production `cv_core::store::Store`. `.cv/store/docs.jsonl` is truth and the app-data index is rebuildable. The workbench uses only `put` for `shell.journal`. Research smart mailboxes evaluate predicates in memory after `cv-notes` loads its own journal, so `query` is proven by conformance tests rather than production use. Wire a production consumer or narrow the port when a lane needs durable predicate queries | issue #327 |
| Packaging signing and physical-machine verification | Build | Pinned Boris fetch, bundled lookup, release pipeline and sidecar migrations landed. Signing, notarization and 3-OS launch parity need owner decisions | issue #12, `docs/PACKAGING.md` |
| Acceptance-gate close-out | Build | Every gate was verified green; the issue waits on the maintainer's close-out | issue #11 |
| Standard-site implicit session root | Engine boundary | User-controlled custom session verbs could make Boris create or mutate its implicit `$HOME` sessions root. Pinned Boris requires an absolute `--session-root` while Capture Vector accepts only workspace-relative output paths, so the boundary does not compose. No production app wiring exposes those verbs today; this is not a decision on Boris-native v1 publish scope, but needs a hardening decision before `Engine::run` exposes user-controlled custom session verbs | issue #222, round-36 verifier candidate |

Open question for the maintainer:

- Should #11 close now that its gates are verified, so its row can go?

Rules:

- Add an entry when you land a shortcut; remove it when the issue closes.
- Do not use the ledger to file normal bugs; use the issue templates.
- A marker without an issue number fails the pre-commit hook.
