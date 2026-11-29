#!/usr/bin/env python3
"""Probe Japanese input replay in real macOS Capture Vector windows.

The synthetic lane replays input-method events through Rune's --window-script.
The native lane uses Kotoeri and generated macOS key events when the login
session and input permissions allow them. Artifacts stay under
target/macos-probe/japanese-replay-*.
"""

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "target/macos-probe"
KOTOERI_METHOD = "com.apple.inputmethod.Kotoeri.RomajiTyping"
KOTOERI_HIRAGANA = "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese"
US_SOURCE = "com.apple.keylayout.US"
KANA = "きょう"
KANJI = "今日"
KEYCODES = {"k": 40, "y": 16, "o": 31, "u": 32, "space": 49, "enter": 36}
MARK = re.compile(r"rune-mark (\S+) ([0-9.]+) ([0-9.]+)")


def run_cmd(args, timeout=15):
    return subprocess.run(
        list(map(str, args)),
        text=True,
        capture_output=True,
        timeout=timeout,
        check=False,
    )


def helper_json(helper, *args):
    result = run_cmd([helper, *args])
    if result.returncode != 0:
        raise RuntimeError(f"{helper.name} {' '.join(map(str, args))}: {result.stderr.strip()}")
    return json.loads(result.stdout)


def compile_swift(output):
    bin_dir = output / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    helper = bin_dir / "japanese-probe"
    control = bin_dir / "japanese-control"
    for source, target in [
        (ROOT / "spike/macos-probe/japanese_probe.swift", helper),
        (ROOT / "spike/macos-probe/japanese_control.swift", control),
    ]:
        result = run_cmd(["swiftc", source, "-o", target], timeout=60)
        if result.returncode != 0:
            raise RuntimeError(f"swiftc {source.name} failed: {result.stderr}")
    return helper, control


def stop(process):
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=8)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=8)


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def script_marks(log_text):
    marks = {}
    for name, script_t, elapsed in MARK.findall(log_text):
        script = float(script_t)
        actual = float(elapsed)
        marks[name] = {"script_t": script, "elapsed": actual, "drift": actual - script}
    return marks


def parse_cv_log(log_text):
    return {
        "marks": script_marks(log_text),
        "script_window": "rune-script-window editor-1-1" in log_text,
        "script_done": "rune-script-done" in log_text,
        "script_errors": [line for line in log_text.splitlines() if "rune-script-error" in line],
    }


def wait_for_file(path, expected, timeout):
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        try:
            text = path.read_text()
        except OSError:
            text = ""
        if text == expected:
            return True, time.monotonic() - started, text
        time.sleep(0.1)
    try:
        text = path.read_text()
    except OSError:
        text = ""
    return False, time.monotonic() - started, text


def synthetic_script(save_time=2.1):
    return [
        {"t": 0.5, "type": "tap", "key": "editor-body"},
        {"t": 0.8, "type": "key", "name": "End"},
        {"t": 1.0, "type": "mark", "name": "focused"},
        {"t": 1.2, "type": "ime", "preedit": KANA, "cursor": [9, 9], "clauses": [[0, 9, True]]},
        {"t": 1.5, "type": "ime", "preedit": KANJI, "cursor": [6, 6], "clauses": [[0, 6, True]]},
        {"t": 1.8, "type": "ime", "commit": KANJI},
        {"t": 2.0, "type": "mark", "name": "commit-sent"},
        {"t": save_time, "type": "key", "name": "s", "cmd": True},
        {"t": save_time + 0.3, "type": "mark", "name": "save-requested"},
    ]


def launch_cv_app(cv_app, project, run_dir, script_path):
    env = os.environ.copy()
    env.update(
        CV_CONFIG_DIR=str(run_dir / "config"),
        CV_PROJECT=str(project),
        CV_EDIT="content/index.md",
        CV_LOG="info",
        CV_LOG_FILE=str(run_dir / "cv.jsonl"),
    )
    log = (run_dir / "app.log").open("w")
    process = subprocess.Popen(
        [
            cv_app,
            "--project", project,
            "--dirs-root", run_dir / "rune",
            "--window", "editor-1-1",
            "--window-script", script_path,
        ],
        cwd=ROOT,
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
    )
    return process, log


def copy_project(run_dir):
    project = run_dir / "corpus"
    shutil.copytree(ROOT / "fixtures/corpus-src/happy", project)
    return project


def synthetic_iteration(cv_app, helper, output, iteration):
    run_dir = output / f"synthetic-{iteration:02d}"
    run_dir.mkdir()
    project = copy_project(run_dir)
    target = project / "content/index.md"
    baseline = target.read_text()
    expected = baseline + KANJI
    script_path = run_dir / "window-script.json"
    script_path.write_text(json.dumps(synthetic_script()))
    process, log = launch_cv_app(cv_app, project, run_dir, script_path)
    started = time.monotonic()
    try:
        saved, save_detected, final = wait_for_file(target, expected, 7.0)
        if saved:
            wait_for_mark(run_dir / "app.log", "save-requested", 2.0)
        windows = helper_json(helper, "windows", str(process.pid)) if process.poll() is None else []
    finally:
        stop(process)
        log.close()
    log_text = (run_dir / "app.log").read_text(errors="replace")
    replay = parse_cv_log(log_text)
    exact = final == expected
    failure_reasons = []
    if not replay["script_window"]:
        failure_reasons.append("window-script did not attach to editor-1-1")
    if replay["script_errors"]:
        failure_reasons.append("window-script reported an error")
    if not replay["script_done"]:
        failure_reasons.append("window-script did not finish")
    if not exact:
        failure_reasons.append("saved file did not gain exactly one 今日 at the document end")
    if final.count(KANJI) != 1:
        failure_reasons.append(f"saved file contains {final.count(KANJI)} copies of 今日")
    if KANA in final:
        failure_reasons.append("saved file contains unconverted kana preedit")
    success = exact and not failure_reasons
    result = {
        "iteration": iteration,
        "success": success,
        "failure_reasons": failure_reasons,
        "saved_exact": exact,
        "save_detected_after_launch_seconds": save_detected if saved else None,
        "wall_seconds": time.monotonic() - started,
        "replay": replay,
        "windows": windows,
        "final_suffix": final[-80:],
    }
    write_json(run_dir / "result.json", result)
    return result


def summarize_synthetic(runs):
    successes = sum(run["success"] for run in runs)
    latencies = [run["save_detected_after_launch_seconds"] for run in runs if run["save_detected_after_launch_seconds"] is not None]
    drifts = {}
    for mark in ["focused", "commit-sent", "save-requested"]:
        values = [run["replay"]["marks"][mark]["drift"] for run in runs if mark in run["replay"]["marks"]]
        if values:
            drifts[mark] = {"min": min(values), "median": statistics.median(values), "max": max(values)}
    failures = {}
    for run in runs:
        for reason in run["failure_reasons"]:
            failures[reason] = failures.get(reason, 0) + 1
    return {
        "iterations": len(runs),
        "successes": successes,
        "success_rate": successes / len(runs) if runs else 0,
        "save_detected_after_launch_seconds": {
            "min": min(latencies) if latencies else None,
            "median": statistics.median(latencies) if latencies else None,
            "max": max(latencies) if latencies else None,
        },
        "mark_drift_seconds": drifts,
        "failure_reasons": failures,
    }


def read_jsonl(path):
    rows = []
    if not path.exists():
        return rows
    for line in path.read_text(errors="replace").splitlines():
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return rows


def send_key(helper, name):
    result = run_cmd([helper, "key", str(KEYCODES[name])])
    if result.returncode != 0:
        raise RuntimeError(f"posting {name} failed: {result.stderr.strip()}")


def window_diff(before, after):
    old = {row.get("number"): row for row in before}
    new = {row.get("number"): row for row in after}
    added = [row for number, row in new.items() if number not in old]
    removed = [row for number, row in old.items() if number not in new]
    changed = []
    for number, row in new.items():
        if number in old and row != old[number]:
            changed.append({"before": old[number], "after": row})
    return {"added": added, "removed": removed, "changed": changed}


def control_attempt(helper, control, run_dir):
    state_path = run_dir / "control-state.jsonl"
    log_path = run_dir / "control.log"
    log = log_path.open("w")
    process = subprocess.Popen([control, state_path, "caf"], stdout=log, stderr=subprocess.STDOUT)
    time.sleep(1.2)
    result = {"pid": process.pid, "keys_sent": False}
    try:
        activation = helper_json(helper, "activate", str(process.pid))
        result["activation"] = activation
        result["frontmost_after_activate"] = activation.get("pid") == process.pid
        if result["frontmost_after_activate"]:
            result["keys_sent"] = True
            for key in ["k", "y", "o", "u"]:
                send_key(helper, key)
                time.sleep(0.13)
            time.sleep(0.5)
            before = helper_json(helper, "windows")
            send_key(helper, "space")
            time.sleep(0.9)
            during = helper_json(helper, "windows")
            send_key(helper, "enter")
            time.sleep(0.6)
            after = helper_json(helper, "windows")
            result["candidate_windows"] = {
                "before": before,
                "during": during,
                "after": after,
                "diff_during": window_diff(before, during),
                "diff_after": window_diff(during, after),
            }
    finally:
        stop(process)
        log.close()
    states = read_jsonl(state_path)
    final = states[-1] if states else {}
    final_string = final.get("string", "")
    result["states"] = len(states)
    result["marked_seen"] = any(row.get("marked", {}).get("length", 0) > 0 for row in states)
    result["strings"] = sorted({row.get("string", "") for row in states})
    result["final_string"] = final_string
    result["committed_suffix"] = final_string[3:] if final_string.startswith("caf") else None
    result["kana_preedit_seen"] = any(KANA in row.get("string", "") for row in states)
    result["conversion_committed"] = bool(
        result["committed_suffix"]
        and result["committed_suffix"] != "kyou"
        and any(ord(char) > 127 for char in result["committed_suffix"])
    )
    return result


def native_focus_script():
    return [
        {"t": 0.5, "type": "tap", "key": "editor-body"},
        {"t": 0.8, "type": "key", "name": "End"},
        {"t": 1.0, "type": "mark", "name": "focused"},
        {"t": 6.2, "type": "key", "name": "s", "cmd": True},
        {"t": 6.5, "type": "mark", "name": "save-requested"},
    ]


def wait_for_mark(log_path, name, timeout):
    deadline = time.monotonic() + timeout
    needle = f"rune-mark {name} "
    while time.monotonic() < deadline:
        if log_path.exists() and needle in log_path.read_text(errors="replace"):
            return True
        time.sleep(0.1)
    return False


def cv_native_attempt(cv_app, helper, output, iteration):
    run_dir = output / f"native-cv-{iteration:02d}"
    run_dir.mkdir()
    project = copy_project(run_dir)
    target = project / "content/index.md"
    baseline = target.read_text()
    script_path = run_dir / "window-script.json"
    script_path.write_text(json.dumps(native_focus_script()))
    process, log = launch_cv_app(cv_app, project, run_dir, script_path)
    result = {"pid": process.pid, "keys_sent": False}
    try:
        result["window_script_focus_mark"] = wait_for_mark(run_dir / "app.log", "focused", 7.0)
        activation = helper_json(helper, "activate", str(process.pid)) if process.poll() is None else {}
        result["activation"] = activation
        result["frontmost_after_activate"] = activation.get("pid") == process.pid
        if result["window_script_focus_mark"] and result["frontmost_after_activate"]:
            result["keys_sent"] = True
            for key in ["k", "y", "o", "u"]:
                send_key(helper, key)
                time.sleep(0.13)
            time.sleep(0.4)
            before = helper_json(helper, "windows")
            send_key(helper, "space")
            time.sleep(0.9)
            during = helper_json(helper, "windows")
            send_key(helper, "enter")
            time.sleep(0.5)
            after = helper_json(helper, "windows")
            result["candidate_windows"] = {
                "before": before,
                "during": during,
                "after": after,
                "diff_during": window_diff(before, during),
                "diff_after": window_diff(during, after),
            }
        deadline = time.monotonic() + 8.0
        final = target.read_text()
        while time.monotonic() < deadline:
            final = target.read_text()
            if final != baseline:
                break
            time.sleep(0.15)
        windows = helper_json(helper, "windows", str(process.pid)) if process.poll() is None else []
    finally:
        stop(process)
        log.close()
    log_text = (run_dir / "app.log").read_text(errors="replace")
    replay = parse_cv_log(log_text)
    suffix = final[len(baseline):] if final.startswith(baseline) else None
    result.update(
        replay=replay,
        windows=windows,
        final_suffix=final[-80:],
        committed_suffix=suffix,
        conversion_committed=bool(suffix and suffix != "kyou" and any(ord(char) > 127 for char in suffix)),
    )
    write_json(run_dir / "result.json", result)
    return result


def native_block_reason(environment):
    frontmost = environment.get("frontmost") or {}
    session = environment.get("session") or {}
    secure_pid = session.get("kCGSSessionSecureInputPID")
    if frontmost.get("bundle") == "com.apple.loginwindow":
        return (
            "loginwindow is frontmost and holds secure input "
            f"(pid {frontmost.get('pid')}, secure-input pid {secure_pid}); "
            "generated keys would go to the lock screen, not to the probe window"
        )
    if not frontmost:
        return "no frontmost application is visible to the probe"
    return None


def native_lane(cv_app, helper, control, output, iterations, environment):
    blocked = native_block_reason(environment)
    native = {
        "status": "blocked" if blocked else "attempted",
        "blocked_reason": blocked,
        "attempts": [],
        "input_source": {"selected": False, "restored": False},
    }
    if blocked:
        return native

    sources = environment.get("kotoeriSources") or []
    parent_was_enabled = any(row.get("id") == KOTOERI_METHOD and row.get("enabled") for row in sources)
    previous_source = environment.get("inputSource") or US_SOURCE
    native["input_source"]["parent_was_enabled"] = parent_was_enabled
    try:
        native["input_source"]["enable"] = helper_json(helper, "enable-source", KOTOERI_METHOD)
        selected = helper_json(helper, "select-source", KOTOERI_HIRAGANA)
        native["input_source"]["select"] = selected
        native["input_source"]["selected"] = selected.get("current") == KOTOERI_HIRAGANA
        for iteration in range(1, iterations + 1):
            run_dir = output / f"native-control-{iteration:02d}"
            run_dir.mkdir()
            control_result = control_attempt(helper, control, run_dir)
            write_json(run_dir / "result.json", control_result)
            app_result = cv_native_attempt(cv_app, helper, output, iteration)
            native["attempts"].append({"iteration": iteration, "control": control_result, "cv_app": app_result})
    finally:
        try:
            helper_json(helper, "select-source", previous_source)
            native["input_source"]["restored"] = True
        except RuntimeError as error:
            native["input_source"]["restore_error"] = str(error)
        if not parent_was_enabled:
            try:
                native["input_source"]["disable"] = helper_json(helper, "disable-source", KOTOERI_METHOD)
            except RuntimeError as error:
                native["input_source"]["disable_error"] = str(error)
    return native


def environment_report(helper):
    environment = helper_json(helper, "environment")
    environment["macOS"] = platform.mac_ver()[0]
    environment["machine"] = platform.machine()
    environment["python"] = platform.python_version()
    rust = run_cmd(["rustc", "--version"])
    environment["rustc"] = rust.stdout.strip() if rust.returncode == 0 else "unavailable"
    rune = run_cmd(["git", "-C", ROOT / "vendor/rune", "rev-parse", "HEAD"])
    environment["rune_rev"] = rune.stdout.strip() if rune.returncode == 0 else "unavailable"
    return environment


def write_transcript(path, report):
    env = report["environment"]
    synthetic = report["synthetic"]["summary"]
    native = report["native"]
    lines = [
        "# macOS Japanese input replay probe transcript",
        "",
        f"Host: macOS {env['macOS']} {env['machine']}, {env['rustc']}, rune {env['rune_rev'][:12]}",
        f"Accessibility trusted: {env['accessibilityTrusted']}",
        f"Screen Recording access: {env['screenCaptureAccess']}",
        f"Frontmost: {json.dumps(env.get('frontmost'), sort_keys=True)}",
        f"Session: {json.dumps(env.get('session'), sort_keys=True)}",
        "",
        "## Synthetic Rune --window-script lane",
        "",
        f"Exact one-shot conversion commits: {synthetic['successes']}/{synthetic['iterations']}",
        f"Success rate: {synthetic['success_rate']:.0%}",
        f"Mark drift seconds: {json.dumps(synthetic['mark_drift_seconds'], sort_keys=True)}",
        f"Save detection after launch seconds: {json.dumps(synthetic['save_detected_after_launch_seconds'], sort_keys=True)}",
        f"Failure reasons: {json.dumps(synthetic['failure_reasons'], sort_keys=True)}",
        "",
        "This lane checks focus acquisition, Rune replay delivery, commit bytes, and",
        "whether preedit text stayed uncommitted. It does not prove that Kotoeri can",
        "deliver those events through the macOS text-input message path. The saved-byte",
        "oracle cannot see marked-text painting, so visual preedit visibility is not",
        "part of the pass count.",
        "",
        "## Native Kotoeri lane",
        "",
        f"Status: {native['status']}",
    ]
    if native.get("blocked_reason"):
        lines.append(f"Blocked: {native['blocked_reason']}")
    for attempt in native.get("attempts", []):
        control = attempt["control"]
        app = attempt["cv_app"]
        lines.extend([
            "",
            f"Attempt {attempt['iteration']}:",
            f"  control frontmost={control.get('frontmost_after_activate')} marked={control.get('marked_seen')} final={control.get('final_string')!r}",
            f"  cv-app frontmost={app.get('frontmost_after_activate')} committed={app.get('conversion_committed')} suffix={app.get('committed_suffix')!r}",
        ])
    lines.extend([
        "",
        "Candidate-window placement: no conclusion unless a native attempt records candidate_windows.",
        "Window-position raw data is in report.json.",
    ])
    path.write_text("\n".join(lines) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--iterations", type=int, default=20, help="synthetic window-script iterations")
    parser.add_argument("--native-iterations", type=int, default=3, help="native Kotoeri iterations when unblocked")
    parser.add_argument("--cv-app", type=Path, default=ROOT / "target/debug/cv-app", help="cv-app binary to probe")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("This probe requires a real macOS desktop")
    cv_app = args.cv_app if args.cv_app.is_absolute() else ROOT / args.cv_app
    if not cv_app.is_file():
        parser.error(f"cv-app binary not found: {cv_app}; build it first")

    OUT.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="japanese-replay-", dir=OUT))
    helper, control = compile_swift(output)
    environment = environment_report(helper)
    environment["screen_capture_note"] = "preflight only; no screen capture was requested"

    synthetic_runs = [synthetic_iteration(cv_app, helper, output, i) for i in range(1, args.iterations + 1)]
    synthetic = {"summary": summarize_synthetic(synthetic_runs), "runs": synthetic_runs}
    native = native_lane(cv_app, helper, control, output, args.native_iterations, environment)
    report = {"environment": environment, "synthetic": synthetic, "native": native}
    write_json(output / "report.json", report)
    write_transcript(output / "transcript.md", report)

    summary = synthetic["summary"]
    synthetic_status = "PASS" if summary["successes"] == summary["iterations"] else "FAIL"
    print(f"{synthetic_status} synthetic window-script exact commits: {summary['successes']}/{summary['iterations']}")
    if native["status"] == "blocked":
        print(f"SKIP native Kotoeri replay: {native['blocked_reason']}")
    else:
        committed = sum(1 for a in native["attempts"] if a["cv_app"].get("conversion_committed"))
        print(f"NATIVE cv-app conversion commits: {committed}/{len(native['attempts'])}")
    print(f"Artifacts: {output.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
