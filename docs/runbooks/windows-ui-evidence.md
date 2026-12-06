# Runbook — Windows UI evidence

This runbook produces an artifact-backed Windows UI evidence bundle at an
exact commit. It is evidence infrastructure, not a support matrix and not a
claim that Capture Vector supports Windows broadly.

## What the bundle proves

A completed bundle records the following evidence in one compressed archive:

- the exact commit, runner facts, OS build, session facts, video-controller
  facts, Rust toolchain, Rune pin check, and command transcript;
- the canonical `scripts/ui-explore.sh` headless scene, interaction, size,
  motion, tree, PNG, and video captures;
- real-window `--window-script` pointer and palette replay logs and native
  traces, when the runner can create windows;
- a real editor companion pass that types into `content/index.md`, saves,
  verifies the save by hash/marker facts, types an unsaved tail, posts
  `WM_CLOSE` to the editor window, and records whether the dirty-close
  window is reopened;
- Windows UI Automation trees and window inventories where the session
  permits them;
- desktop recordings when ffmpeg's `gdigrab` input works in that session;
- wgpu and driver facts, classified conservatively as `software`,
  `hardware-advertised`, or `unknown`.

The compressed bundle also carries `summary.md`, `status.json`, and
`transcript.jsonl`. `artifact-manifest.json` sits beside it and hashes the
uploaded files. The public transcript preserves the exact commands and
allowlisted evidence variables, but operator-home absolute prefixes are
redacted as `~`.

## What it does not prove

- Hardware-GPU behavior. GitHub-hosted Windows runners commonly expose
  Microsoft Basic Render Driver/WARP or another virtual adapter. Read the
  bundle's rasterizer classification rather than inferring hardware support.
- The OS pointer-message path. Pinned Rune documents that `--window-script`
  injects app-side input into a real window but cannot show system pointer
  messages, DPI/delta scaling, the system cursor, or native hover tracking.
- Native interaction element trees or native videos through Rune itself. At
  the pinned Rune revision `--window-script` cannot combine with `--tree` or
  `--video`; the collector records this boundary and pairs native logs,
  traces, UIA trees, and optional external desktop video with the separate
  headless trees/videos.
- IME composition, physical machines, hardware diversity, or broad Windows
  support.

If a pass cannot run, do not delete the missing scope from the report. The
summary must retain the exact OS, permission, session, tooling, or
rasterizer blocker.

## GitHub-hosted runner path (preferred)

1. Open **Actions → windows-ui-evidence** in the repository. The workflow
   uses the explicit `windows-2022` runner label and records the concrete
   image version inside each artifact.
2. Choose **Run workflow**. Select the branch or ref that has the commit to
   evidence. For a manual run at an exact commit, use a branch or tag that
   points at that commit.
3. Wait for the **Windows UI evidence bundle** job. The job can take much
   longer than ordinary CI because WARP renders the full debug capture
   matrix in software.
4. Download the artifact named
   `windows-ui-evidence-<full-commit-sha>-run-<run-id>-attempt-<n>`.
   GitHub keeps it for 90 days, independent of the disposed runner
   workspace.
5. Inspect `summary.md` first, then open
   `windows-ui-evidence-<full-commit-sha>.tar.gz` for the complete payload.
6. When citing the evidence, cite the commit, workflow run, artifact name,
   rasterizer classification, and limitations. Do not cite it as general
   Windows support.

Once the workflow is on the default branch, it also runs on pull requests
that change the collector or its runbook, so a harness change produces its
own evidence artifact before merge.

## Manual cloud-runner path

Use this path when a cloud Windows machine with a desktop session is needed.
Do not install or use a local VM or container runtime for it. Use a clean,
dedicated desktop: desktop video, UIA trees, screenshots, and window titles
can capture whatever is visible in that session.

1. Provision a cloud Windows Server or Windows desktop runner. Record the
   exact image, OS build, display driver, session type, and whether the
   machine has a hardware GPU or WARP.
2. Install Git, Python 3.10 or newer, Rust 1.99.1, and ffmpeg 9.0.2.
   Do not install a container runtime for this lane.
3. Check out the exact commit and make sure the worktree is clean.
4. From the repository root, run:

   ```powershell
   python scripts\windows-ui-evidence.py --output target\windows-ui-evidence
   ```

5. Keep the generated `target\windows-ui-evidence\artifact-*` directory.
   Upload `windows-ui-evidence-<sha>.tar.gz`, `summary.md`, and
   `artifact-manifest.json` to a durable location before deleting the cloud
   runner.
6. Verify the uploaded bytes against the SHA-256 values in
   `artifact-manifest.json` after downloading them once.

## Triage

- `harness/setup failure`: the artifact is partial. Read
  `commands/cargo-build-cv-app.stderr.txt`, `commands/fetch-rune.*`, or the
  failing command named in `transcript.jsonl`.
- `rune-script-error ... no frame was drawn within 10 s`: the runner did not
  present a real first frame. Preserve the log; this is environment or
  rasterizer evidence, not permission to skip native evidence silently.
- No editor hwnd: inspect `editor.before-close.windows.json` and the app
  log. A missing window in the enumeration is a session/desktop boundary;
  a present window with no reopened hwnd after `WM_CLOSE` is app evidence.
- No video: read the matching `*.ffmpeg.log`. Absent ffmpeg, unsupported
  `gdigrab`, a blank service desktop, or permissions must remain explicit
  in the summary.
- Unknown rasterizer: inspect `metadata/video-controllers.json` and
  `ui-explore-windows/env/gpu.txt`. Never upgrade `unknown` to hardware by
  inference.
