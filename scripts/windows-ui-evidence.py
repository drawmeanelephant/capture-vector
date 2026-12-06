#!/usr/bin/env python3
"""Collect durable Windows UI evidence for Capture Vector.

The script is Windows-only in normal use. It orchestrates the repository's
canonical ui-explore headless captures, then attempts real-window
`--window-script`, editor save, and dirty-close evidence without hiding OS,
permission, rasterizer, or Rune tooling blockers. It writes one compressed
artifact bundle plus a summary and manifest under the output directory.
"""

from __future__ import annotations

import argparse
import ctypes
import datetime as dt
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

ROOT = Path(__file__).resolve().parents[1]
SCRIPT_DIR = str(Path(__file__).resolve().parent)
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)
from windows_ui_evidence_lib import (
    ARTIFACT_SCHEMA,
    build_summary,
    collect_gpu_line,
    copy_tree_if_exists,
    editor_script,
    evidence_gaps,
    parse_runs_tsv,
    read_video_names,
    scrub_home_paths,
)
SAFE_ENV_OVERRIDE_KEYS = {
    "CV_EDIT",
    "CV_EXPLORE_VIDEO",
    "CV_LOG",
    "CV_LOG_FILE",
    "RUNE_GPU_LOG",
}
SECRET_KEY_PARTS = ("secret", "password", "token", "nsec")
SOFTWARE_RASTERIZER_PARTS = (
    "warp",
    "microsoft basic render",
    "microsoft basic display",
    "llvmpipe",
    "softpipe",
    "swrast",
    "software",
)
HARDWARE_VENDOR_PARTS = ("nvidia", "amd", "radeon", "intel")
WHITELISTED_RUNNER_ENV = (
    "GITHUB_ACTIONS",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_RUN_ID",
    "GITHUB_SHA",
    "GITHUB_REF",
    "RUNNER_ARCH",
    "RUNNER_OS",
    "RUNNER_NAME",
    "ImageOS",
    "ImageVersion",
)


def utc_now() -> str:
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def secretish(key: str) -> bool:
    lowered = key.lower()
    return any(part in lowered for part in SECRET_KEY_PARTS)


def recordable_env(env: dict[str, str] | None) -> dict[str, str]:
    if not env:
        return {}
    return {
        key: value
        for key, value in env.items()
        if key in SAFE_ENV_OVERRIDE_KEYS and not secretish(key)
    }


def classify_rasterizer(gpu_lines: list[str], video_names: list[str]) -> str:
    combined = "\n".join(gpu_lines + video_names).lower()
    if any(part in combined for part in SOFTWARE_RASTERIZER_PARTS):
        return "software"
    if any(part in combined for part in HARDWARE_VENDOR_PARTS):
        return "hardware-advertised"
    return "unknown"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_bytes_if_possible(path: Path) -> bytes | None:
    try:
        return path.read_bytes()
    except OSError:
        return None


def file_facts(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {"exists": False}
    data = read_bytes_if_possible(path)
    if data is None:
        return {"exists": True, "error": "file exists but could not be read"}
    return {
        "exists": True,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def file_contains(path: Path, needle: bytes) -> bool:
    data = read_bytes_if_possible(path)
    return data is not None and needle in data


def wait_for_file_bytes(path: Path, needle: bytes, timeout_s: float) -> bool:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if file_contains(path, needle):
            return True
        time.sleep(0.1)
    return file_contains(path, needle)


def command_display(argv: list[str]) -> str:
    if os.name == "nt":
        return subprocess.list2cmdline(argv)
    return " ".join(argv)


class Transcript:
    def __init__(self, path: Path):
        self.path = path
        path.parent.mkdir(parents=True, exist_ok=True)
        self._handle = path.open("w", encoding="utf-8", newline="\n")

    def write(self, event: str, **fields: Any) -> None:
        record = {"at": utc_now(), "event": event, **fields}
        self._handle.write(json.dumps(record, ensure_ascii=False, sort_keys=True) + "\n")
        self._handle.flush()

    def close(self) -> None:
        self._handle.close()


@dataclass
class CommandResult:
    name: str
    argv: list[str]
    exit_code: int
    timed_out: bool
    duration_s: float
    stdout_path: Path
    stderr_path: Path


def terminate_process_tree(process: subprocess.Popen[Any]) -> None:
    if process.poll() is not None:
        return
    if os.name == "nt":
        subprocess.run(
            ["taskkill", "/PID", str(process.pid), "/T", "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    else:
        process.kill()


def git_bash_command(*args: str) -> list[str]:
    if os.name == "nt":
        roots = [os.environ.get("ProgramFiles", ""), r"C:\Program Files"]
        for root in roots:
            candidate = Path(root) / "Git" / "bin" / "bash.exe"
            if root and candidate.exists():
                return [str(candidate), *args]
    return ["bash", *args]


def run_command(
    transcript: Transcript,
    commands_dir: Path,
    name: str,
    argv: list[str],
    *,
    cwd: Path = ROOT,
    env_overrides: dict[str, str] | None = None,
    timeout_s: float = 120.0,
) -> CommandResult:
    safe_name = re.sub(r"[^A-Za-z0-9_.-]+", "-", name)
    stdout_path = commands_dir / f"{safe_name}.stdout.txt"
    stderr_path = commands_dir / f"{safe_name}.stderr.txt"
    commands_dir.mkdir(parents=True, exist_ok=True)
    argv_text = [str(part) for part in argv]
    env = os.environ.copy()
    if env_overrides:
        env.update(env_overrides)
    transcript.write(
        "command-start",
        name=name,
        argv=argv_text,
        command=command_display(argv_text),
        cwd=str(cwd),
        env=recordable_env(env_overrides),
        timeout_s=timeout_s,
    )
    started = time.monotonic()
    timed_out = False
    exit_code = 127
    with stdout_path.open("wb") as stdout, stderr_path.open("wb") as stderr:
        try:
            process = subprocess.Popen(
                argv_text,
                cwd=str(cwd),
                env=env,
                stdout=stdout,
                stderr=stderr,
                stdin=subprocess.DEVNULL,
            )
        except OSError as error:
            stderr.write(f"{error}\n".encode("utf-8", errors="replace"))
            exit_code = 127
        else:
            try:
                exit_code = process.wait(timeout=timeout_s)
            except subprocess.TimeoutExpired:
                timed_out = True
                terminate_process_tree(process)
                try:
                    exit_code = process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    exit_code = process.wait()
    duration = time.monotonic() - started
    result = CommandResult(
        name=name,
        argv=argv_text,
        exit_code=exit_code,
        timed_out=timed_out,
        duration_s=duration,
        stdout_path=stdout_path,
        stderr_path=stderr_path,
    )
    transcript.write(
        "command-finish",
        name=name,
        exit_code=exit_code,
        timed_out=timed_out,
        duration_s=round(duration, 3),
        stdout=str(stdout_path),
        stderr=str(stderr_path),
    )
    return result


class Rect(ctypes.Structure):
    _fields_ = [
        ("left", ctypes.c_long),
        ("top", ctypes.c_long),
        ("right", ctypes.c_long),
        ("bottom", ctypes.c_long),
    ]


def enum_windows() -> dict[str, Any]:
    if os.name != "nt":
        return {"supported": False, "error": "window enumeration requires Windows", "windows": []}
    windows: list[dict[str, Any]] = []
    try:
        user32 = ctypes.windll.user32
        enum_proc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

        def callback(hwnd: int, _lparam: int) -> bool:
            hwnd_ptr = ctypes.c_void_p(hwnd)
            if not user32.IsWindowVisible(hwnd_ptr):
                return True
            length = user32.GetWindowTextLengthW(hwnd_ptr)
            buffer = ctypes.create_unicode_buffer(length + 1)
            user32.GetWindowTextW(hwnd_ptr, buffer, length + 1)
            pid = ctypes.c_ulong(0)
            user32.GetWindowThreadProcessId(hwnd_ptr, ctypes.byref(pid))
            rect = Rect()
            user32.GetWindowRect(hwnd_ptr, ctypes.byref(rect))
            windows.append(
                {
                    "hwnd": int(hwnd or 0),
                    "pid": int(pid.value),
                    "title": buffer.value,
                    "rect": {
                        "left": rect.left,
                        "top": rect.top,
                        "right": rect.right,
                        "bottom": rect.bottom,
                    },
                }
            )
            return True

        if not user32.EnumWindows(enum_proc(callback), 0):
            return {"supported": True, "error": "EnumWindows returned false", "windows": windows}
        return {"supported": True, "error": None, "windows": windows}
    except Exception as error:  # ctypes raises several platform-specific exceptions.
        return {"supported": True, "error": str(error), "windows": windows}


def process_windows(pid: int) -> dict[str, Any]:
    report = enum_windows()
    report["windows"] = [window for window in report.get("windows", []) if window.get("pid") == pid]
    return report


def is_editor_window(window: dict[str, Any]) -> bool:
    return str(window.get("title", "")).endswith("Capture Vector — editor")


def post_close_window(hwnd: int) -> dict[str, Any]:
    if os.name != "nt":
        return {"posted": False, "error": "WM_CLOSE requires Windows"}
    try:
        user32 = ctypes.windll.user32
        posted = bool(user32.PostMessageW(ctypes.c_void_p(hwnd), 0x0010, 0, 0))
        return {"posted": posted, "error": None if posted else "PostMessageW(WM_CLOSE) returned false"}
    except Exception as error:
        return {"posted": False, "error": str(error)}


def close_process_windows(pid: int) -> dict[str, Any]:
    inventory = process_windows(pid)
    posts = []
    for window in inventory.get("windows", []):
        result = post_close_window(int(window["hwnd"]))
        posts.append({"hwnd": window["hwnd"], "title": window.get("title", ""), **result})
    return {"inventory": inventory, "posts": posts}


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")


class PipeReader:
    def __init__(self, stream: Any, path: Path):
        self.lines: list[str] = []
        self._path = path
        self._thread = threading.Thread(target=self._read, args=(stream,), daemon=True)
        self._thread.start()

    def _read(self, stream: Any) -> None:
        with self._path.open("w", encoding="utf-8", newline="\n") as output:
            for line in iter(stream.readline, ""):
                self.lines.append(line.rstrip("\r\n"))
                output.write(line)

    def join(self, timeout_s: float = 5.0) -> None:
        self._thread.join(timeout_s)


def parse_script_lines(lines: list[str]) -> dict[str, Any]:
    window = None
    marks = []
    done = None
    error = None
    for line in lines:
        if line.startswith("rune-script-window "):
            window = line.removeprefix("rune-script-window ").strip()
        elif line.startswith("rune-mark "):
            marks.append(line)
        elif line.startswith("rune-script-done "):
            done = line
        elif line.startswith("rune-script-error "):
            error = line
    return {"window": window, "marks": marks, "done": done, "error": error}


def capture_uia_tree(
    transcript: Transcript,
    commands_dir: Path,
    hwnd: int,
    out_file: Path,
    name: str,
) -> dict[str, Any]:
    powershell = shutil.which("powershell") or shutil.which("pwsh")
    if not powershell:
        return {"captured": False, "error": "neither powershell nor pwsh is on PATH"}
    script = ROOT / "scripts" / "windows-uia-tree.ps1"
    result = run_command(
        transcript,
        commands_dir,
        name,
        [
            powershell,
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            str(script),
            "-WindowHandle",
            str(hwnd),
            "-OutFile",
            str(out_file),
        ],
        timeout_s=45,
    )
    captured = result.exit_code == 0 and out_file.exists() and out_file.stat().st_size > 0
    report: dict[str, Any] = {
        "captured": captured,
        "exit_code": result.exit_code,
        "timed_out": result.timed_out,
        "path": str(out_file),
    }
    if not captured:
        stderr = result.stderr_path.read_text(encoding="utf-8", errors="replace") if result.stderr_path.exists() else ""
        report["error"] = stderr.strip() or "UIA capture wrote no tree"
    return report


def capture_process_inventory(pid: int, out_file: Path) -> dict[str, Any]:
    inventory = process_windows(pid)
    write_json(out_file, inventory)
    return inventory


def choose_window(inventory: dict[str, Any], *, editor: bool) -> dict[str, Any] | None:
    windows = inventory.get("windows", [])
    if editor:
        matches = [window for window in windows if is_editor_window(window)]
    else:
        matches = [window for window in windows if not is_editor_window(window)] or windows
    return matches[0] if matches else None


def run_windowed_script(
    transcript: Transcript,
    commands_dir: Path,
    name: str,
    argv: list[str],
    out_dir: Path,
    *,
    env_overrides: dict[str, str] | None = None,
    timeout_s: float = 60.0,
    after_script: Callable[[subprocess.Popen[Any], dict[str, Any]], None] | None = None,
) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    log_path = out_dir / f"{name}.log"
    argv_text = [str(part) for part in argv]
    env = os.environ.copy()
    if env_overrides:
        env.update(env_overrides)
    transcript.write(
        "command-start",
        name=name,
        argv=argv_text,
        command=command_display(argv_text),
        cwd=str(ROOT),
        env=recordable_env(env_overrides),
        timeout_s=timeout_s,
    )
    started = time.monotonic()
    result: dict[str, Any] = {"name": name, "argv": argv_text, "outcome": "not-started"}
    try:
        process = subprocess.Popen(
            argv_text,
            cwd=str(ROOT),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            stdin=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as error:
        result.update({"outcome": "launch-failed", "error": str(error)})
        log_path.write_text(str(error) + "\n", encoding="utf-8")
        transcript.write("command-finish", name=name, exit_code=127, timed_out=False, duration_s=0.0, stdout=str(log_path), stderr="")
        write_json(out_dir / f"{name}.result.json", result)
        return result

    reader = PipeReader(process.stdout, log_path)
    deadline = time.monotonic() + timeout_s
    outcome = "timeout"
    while time.monotonic() < deadline:
        parsed = parse_script_lines(reader.lines)
        if parsed["error"]:
            outcome = "script-error"
            break
        if parsed["done"]:
            outcome = "script-done"
            break
        if process.poll() is not None:
            outcome = "process-exited"
            break
        time.sleep(0.1)

    parsed = parse_script_lines(reader.lines)
    result.update(
        {
            "outcome": outcome,
            "script": parsed,
            "pid": process.pid,
            "waited_s": round(time.monotonic() - started, 3),
        }
    )
    if outcome in {"script-done", "script-error"} and after_script:
        time.sleep(0.5)
        try:
            after_script(process, result)
        except Exception as error:
            result["after_script_error"] = str(error)

    close_report = close_process_windows(process.pid)
    result["close"] = close_report
    close_deadline = time.monotonic() + 10.0
    while process.poll() is None and time.monotonic() < close_deadline:
        time.sleep(0.1)
    if process.poll() is None:
        result["forced_termination"] = True
        terminate_process_tree(process)
    else:
        result["forced_termination"] = False
    exit_code = process.wait()
    reader.join()
    duration = time.monotonic() - started
    result["exit_code"] = exit_code
    result["duration_s"] = round(duration, 3)
    transcript.write(
        "command-finish",
        name=name,
        exit_code=exit_code,
        timed_out=(outcome == "timeout"),
        duration_s=round(duration, 3),
        stdout=str(log_path),
        stderr="",
    )
    write_json(out_dir / f"{name}.result.json", result)
    return result


def start_screen_recording(transcript: Transcript, name: str, out_file: Path) -> tuple[dict[str, Any], subprocess.Popen[Any] | None]:
    report: dict[str, Any] = {"path": str(out_file), "status": "not-started"}
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        report.update({"status": "unavailable", "blocker": "ffmpeg is not on PATH"})
        return report, None
    log_path = out_file.with_suffix(".ffmpeg.log")
    argv = [
        ffmpeg,
        "-hide_banner",
        "-loglevel",
        "warning",
        "-y",
        "-f",
        "gdigrab",
        "-framerate",
        "10",
        "-i",
        "desktop",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        str(out_file),
    ]
    transcript.write("command-start", name=name, argv=argv, command=command_display(argv), cwd=str(ROOT), env={}, timeout_s=None)
    try:
        log_handle = log_path.open("wb")
        process = subprocess.Popen(
            argv,
            cwd=str(ROOT),
            stdin=subprocess.PIPE,
            stdout=log_handle,
            stderr=subprocess.STDOUT,
        )
    except OSError as error:
        report.update({"status": "launch-failed", "blocker": str(error)})
        transcript.write("command-finish", name=name, exit_code=127, timed_out=False, duration_s=0.0, stdout=str(log_path), stderr="")
        return report, None
    time.sleep(0.5)
    if process.poll() is not None:
        report.update({"status": "exited-at-start", "exit_code": process.returncode, "log": str(log_path)})
    else:
        report.update({"status": "recording", "log": str(log_path), "pid": process.pid})
    report["_log_handle"] = log_handle
    return report, process


def stop_screen_recording(transcript: Transcript, name: str, report: dict[str, Any], process: subprocess.Popen[Any] | None) -> dict[str, Any]:
    started = time.monotonic()
    if process is not None:
        if process.poll() is None:
            try:
                if process.stdin:
                    process.stdin.write(b"q\n")
                    process.stdin.flush()
            except (BrokenPipeError, OSError):
                pass
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                terminate_process_tree(process)
                process.wait()
        report["exit_code"] = process.returncode
    handle = report.pop("_log_handle", None)
    if handle is not None:
        handle.close()
    path = Path(report["path"])
    report["bytes"] = path.stat().st_size if path.exists() else 0
    if report["status"] == "recording":
        report["status"] = "captured" if report["bytes"] > 0 else "no-output"
    transcript.write(
        "command-finish",
        name=name,
        exit_code=report.get("exit_code", 0),
        timed_out=False,
        duration_s=round(time.monotonic() - started, 3),
        stdout=str(report.get("log", "")),
        stderr="",
    )
    return report


def platform_session_facts() -> dict[str, Any]:
    facts: dict[str, Any] = {"os_name": os.name, "platform": sys.platform}
    if os.name != "nt":
        return facts
    try:
        kernel32 = ctypes.windll.kernel32
        session_id = ctypes.c_ulong(0)
        if kernel32.ProcessIdToSessionId(os.getpid(), ctypes.byref(session_id)):
            facts["process_session_id"] = int(session_id.value)
        user32 = ctypes.windll.user32
        facts["remote_session_metric"] = int(user32.GetSystemMetrics(0x1000))
        facts["system_dpi"] = int(user32.GetDpiForSystem()) if hasattr(user32, "GetDpiForSystem") else None
    except Exception as error:
        facts["session_fact_error"] = str(error)
    return facts


def capture_platform_facts(transcript: Transcript, commands_dir: Path, metadata_dir: Path) -> None:
    metadata_dir.mkdir(parents=True, exist_ok=True)
    runner_env = {key: os.environ[key] for key in WHITELISTED_RUNNER_ENV if key in os.environ and not secretish(key)}
    write_json(metadata_dir / "runner.json", runner_env)
    write_json(metadata_dir / "session.json", platform_session_facts())

    facts = [
        ("os-version", ["cmd", "/c", "ver"], "os-version.txt"),
        (
            "os-cim",
            ["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_OperatingSystem | Select-Object Caption,Version,BuildNumber,OSArchitecture | ConvertTo-Json -Compress"],
            "os-cim.json",
        ),
        (
            "video-controllers",
            ["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,VideoModeDescription,AdapterRAM,PNPDeviceID,Status | ConvertTo-Json -Compress"],
            "video-controllers.json",
        ),
        (
            "computer-system",
            ["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_ComputerSystem | Select-Object Manufacturer,Model,TotalPhysicalMemory | ConvertTo-Json -Compress"],
            "computer-system.json",
        ),
        (
            "processor",
            ["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors | ConvertTo-Json -Compress"],
            "processor.json",
        ),
    ]
    for name, argv, output_name in facts:
        if argv[0] == "powershell" and not (shutil.which("powershell") or shutil.which("pwsh")):
            continue
        if argv[0] == "powershell":
            argv[0] = shutil.which("powershell") or shutil.which("pwsh") or "powershell"
        result = run_command(transcript, commands_dir, f"fact-{name}", argv, timeout_s=30)
        if result.stdout_path.exists():
            shutil.copyfile(result.stdout_path, metadata_dir / output_name)

    for name, argv in [
        ("git-head", ["git", "rev-parse", "HEAD"]),
        ("git-status", ["git", "status", "--porcelain"]),
        ("rustc-version", ["rustc", "-V"]),
        ("cargo-version", ["cargo", "-V"]),
        ("ffmpeg-version", ["ffmpeg", "-version"]),
    ]:
        result = run_command(transcript, commands_dir, f"fact-{name}", argv, timeout_s=30)
        shutil.copyfile(result.stdout_path, metadata_dir / f"{name}.txt")


def run_shell_interactions(
    transcript: Transcript,
    commands_dir: Path,
    ui_out: Path,
    bin_path: Path,
) -> dict[str, Any]:
    native_dir = ui_out / "native"
    scripts_dir = ui_out / "scripts"
    reports: dict[str, Any] = {}
    for name in ("pointer", "palette"):
        script = scripts_dir / f"{name}.json"
        if not script.exists():
            reports[name] = {"outcome": "harness-blocked", "blocker": f"missing {script}"}
            continue
        recording, recorder = start_screen_recording(transcript, f"record-{name}", native_dir / f"{name}.desktop.mp4")

        def after(process: subprocess.Popen[Any], result: dict[str, Any], *, pass_name: str = name) -> None:
            inventory_path = native_dir / f"{pass_name}.windows.json"
            inventory = capture_process_inventory(process.pid, inventory_path)
            result["window_inventory"] = str(inventory_path)
            window = choose_window(inventory, editor=False)
            if window is None:
                result["uia"] = {
                    "captured": False,
                    "error": inventory.get("error") or "no visible process window was enumerated",
                }
            else:
                result["uia"] = capture_uia_tree(
                    transcript,
                    commands_dir,
                    int(window["hwnd"]),
                    native_dir / f"{pass_name}.uia.json",
                    f"uia-{pass_name}",
                )

        result = run_windowed_script(
            transcript,
            commands_dir,
            f"native-{name}",
            [
                str(bin_path),
                "--scene",
                "pages",
                "--window-script",
                str(script),
                "--native",
                "--trace",
                str(native_dir / f"{name}.trace.jsonl"),
            ],
            native_dir,
            env_overrides={"RUNE_GPU_LOG": "1"},
            timeout_s=75,
            after_script=after,
        )
        result["screen_recording"] = stop_screen_recording(transcript, f"record-{name}", recording, recorder)
        write_json(native_dir / f"{name}.result.json", result)
        reports[name] = result
    return reports


def discover_editor_key(
    transcript: Transcript,
    commands_dir: Path,
    bin_path: Path,
    workspace: Path,
) -> tuple[str, str]:
    result = run_command(
        transcript,
        commands_dir,
        "editor-list-windows",
        [str(bin_path), "--project", str(workspace), "--list-windows"],
        env_overrides={"CV_EDIT": "content/index.md"},
        timeout_s=45,
    )
    text = result.stdout_path.read_text(encoding="utf-8", errors="replace") if result.stdout_path.exists() else ""
    matches = re.findall(r"(?m)^editor-\d+-\d+\s*$", text)
    if matches:
        return matches[0].strip(), "list-windows"
    return "editor-1-1", "fallback: first companion WindowId(1) plus first host open is editor-1-1; list-windows did not disclose the dynamic key"


def run_editor_evidence(
    transcript: Transcript,
    commands_dir: Path,
    ui_out: Path,
    bin_path: Path,
) -> dict[str, Any]:
    native_dir = ui_out / "native"
    scripts_dir = ui_out / "scripts"
    scripts_dir.mkdir(parents=True, exist_ok=True)
    script_path = scripts_dir / "editor-windows.json"
    script_path.write_text(json.dumps(editor_script(), indent=2) + "\n", encoding="utf-8")

    scratch = Path(tempfile.mkdtemp(prefix="cv-win-evidence-"))
    report: dict[str, Any] = {"scratch_policy": "temporary workspace is deleted after hashes and booleans are recorded"}
    try:
        workspace = scratch / "happy"
        shutil.copytree(ROOT / "fixtures" / "corpus-src" / "happy", workspace)
        page = workspace / "content" / "index.md"
        before = file_facts(page)
        key, key_source = discover_editor_key(transcript, commands_dir, bin_path, workspace)
        log_file = native_dir / "editor.cv-log.jsonl"
        recording, recorder = start_screen_recording(transcript, "record-editor", native_dir / "editor.desktop.mp4")
        marker = b"cv windows evidence typed input"
        dirty_tail = b"CV-DIRTY-TAIL"

        def after(process: subprocess.Popen[Any], result: dict[str, Any]) -> None:
            saved_marker_present = wait_for_file_bytes(page, marker, 6)
            page_bytes = read_bytes_if_possible(page) if page.exists() else None
            save_evidence = {
                "before": before,
                "saved_marker_present": saved_marker_present,
                "after": file_facts(page),
                "dirty_tail_absent_from_disk": (dirty_tail not in page_bytes) if page_bytes is not None else None,
                "marker_is_evidence_text_not_page_body": True,
            }
            result["save_evidence"] = save_evidence
            write_json(native_dir / "editor.save-evidence.json", save_evidence)

            inventory_path = native_dir / "editor.before-close.windows.json"
            inventory = capture_process_inventory(process.pid, inventory_path)
            result["window_inventory"] = str(inventory_path)
            window = choose_window(inventory, editor=True)
            dirty_report: dict[str, Any] = {"attempted": window is not None}
            if window is None:
                dirty_report["blocker"] = inventory.get("error") or "no visible editor window was enumerated"
                result["uia_before_close"] = {"captured": False, "error": dirty_report["blocker"]}
            else:
                hwnd = int(window["hwnd"])
                result["uia_before_close"] = capture_uia_tree(
                    transcript,
                    commands_dir,
                    hwnd,
                    native_dir / "editor.before-close.uia.json",
                    "uia-editor-before-close",
                )
                dirty_report["initial_window"] = window
                dirty_report["post"] = post_close_window(hwnd)
                if not dirty_report["post"].get("posted"):
                    dirty_report["blocker"] = f"WM_CLOSE post failed: {dirty_report['post'].get('error')}"
                deadline = time.monotonic() + 10
                reopened = None
                while time.monotonic() < deadline:
                    current = process_windows(process.pid)
                    candidates = [
                        candidate
                        for candidate in current.get("windows", [])
                        if is_editor_window(candidate) and int(candidate["hwnd"]) != hwnd
                    ]
                    if candidates:
                        reopened = candidates[0]
                        break
                    time.sleep(0.2)
                dirty_report["reopened"] = reopened is not None
                dirty_report["reopened_window"] = reopened
                after_inventory = process_windows(process.pid)
                write_json(native_dir / "editor.after-close.windows.json", after_inventory)
                if reopened is not None:
                    dirty_report["uia_after_reopen"] = capture_uia_tree(
                        transcript,
                        commands_dir,
                        int(reopened["hwnd"]),
                        native_dir / "editor.after-reopen.uia.json",
                        "uia-editor-after-reopen",
                    )
                elif "error" not in dirty_report:
                    dirty_report["blocker"] = "no new editor hwnd appeared within 10 s after WM_CLOSE"
            result["dirty_close"] = dirty_report
            write_json(native_dir / "editor.dirty-close.json", dirty_report)

        result = run_windowed_script(
            transcript,
            commands_dir,
            "native-editor",
            [
                str(bin_path),
                "--project",
                str(workspace),
                "--window",
                key,
                "--window-script",
                str(script_path),
                "--native",
                "--trace",
                str(native_dir / "editor.trace.jsonl"),
            ],
            native_dir,
            env_overrides={
                "CV_EDIT": "content/index.md",
                "CV_LOG": "info",
                "CV_LOG_FILE": str(log_file),
                "RUNE_GPU_LOG": "1",
            },
            timeout_s=90,
            after_script=after,
        )
        result["editor_window_key"] = key
        result["editor_window_key_source"] = key_source
        result["screen_recording"] = stop_screen_recording(transcript, "record-editor", recording, recorder)
        write_json(native_dir / "editor.result.json", result)
        report.update(result)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    return report


def package_artifacts(run_dir: Path, output_root: Path, status: dict[str, Any]) -> Path:
    payload = run_dir / "payload"
    payload.mkdir(parents=True, exist_ok=True)
    ui_out = ROOT / "target" / "ui-explore" / "windows"
    copy_tree_if_exists(ui_out, payload / "ui-explore-windows")
    copy_tree_if_exists(run_dir / "metadata", payload / "metadata")
    copy_tree_if_exists(run_dir / "commands", payload / "commands")
    if (run_dir / "transcript.jsonl").exists():
        shutil.copyfile(run_dir / "transcript.jsonl", payload / "transcript.jsonl")
    write_json(payload / "status.json", status)
    (payload / "summary.md").write_text(build_summary(status), encoding="utf-8")
    archives_dir = payload / "ui-explore-archives"
    archives_dir.mkdir(parents=True, exist_ok=True)
    for archive in sorted((ROOT / "target").glob("ui-explore-windows-*.tar.gz")):
        shutil.copyfile(archive, archives_dir / archive.name)
    status["home_paths_scrubbed_files"] = scrub_home_paths(payload)
    write_json(payload / "status.json", status)

    artifact_dir = output_root / f"artifact-{status['run_key']}"
    artifact_dir.mkdir(parents=True, exist_ok=True)
    commit = status.get("commit") or "unknown"
    bundle = artifact_dir / f"windows-ui-evidence-{commit}.tar.gz"
    with tarfile.open(bundle, "w:gz") as tar:
        for path in sorted(payload.rglob("*")):
            if path.is_file():
                tar.add(path, arcname=path.relative_to(payload))
    shutil.copyfile(payload / "summary.md", artifact_dir / "summary.md")
    entries = []
    for path in sorted(artifact_dir.rglob("*")):
        if path.is_file() and path.name != "artifact-manifest.json":
            entries.append(
                {
                    "path": path.name,
                    "bytes": path.stat().st_size,
                    "sha256": sha256_file(path),
                }
            )
    write_json(artifact_dir / "artifact-manifest.json", {"schema": ARTIFACT_SCHEMA, "files": entries})
    return artifact_dir


def collect(output_root: Path) -> int:
    if os.name != "nt":
        print("windows-ui-evidence: this collector must run on Windows", file=sys.stderr)
        return 2

    commit = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=False
    ).stdout.strip() or "unknown"
    run_id = os.environ.get("GITHUB_RUN_ID", "local")
    attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "1")
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run_key = f"{stamp}-{run_id}-{attempt}-{commit[:12]}"
    run_dir = output_root / f"run-{run_key}"
    commands_dir = run_dir / "commands"
    metadata_dir = run_dir / "metadata"
    run_dir.mkdir(parents=True, exist_ok=True)
    transcript = Transcript(run_dir / "transcript.jsonl")
    status: dict[str, Any] = {
        "schema": ARTIFACT_SCHEMA,
        "run_key": run_key,
        "commit": commit,
        "started_at": utc_now(),
        "blockers": [],
        "harness_errors": [],
        "phase_outcomes": {},
    }
    transcript.write("run-start", schema=ARTIFACT_SCHEMA, commit=commit, run_key=run_key)
    harness_failure = False

    def phase(name: str, fn: Callable[[], Any]) -> Any:
        nonlocal harness_failure
        try:
            value = fn()
            status["phase_outcomes"][name] = "completed"
            return value
        except Exception as error:
            harness_failure = True
            status["harness_errors"].append(f"{name}: {error}")
            status["phase_outcomes"][name] = f"harness error: {error}"
            transcript.write("phase-error", name=name, error=str(error))
            return None

    try:
        phase("platform-facts", lambda: capture_platform_facts(transcript, commands_dir, metadata_dir))
        fetch = phase("fetch-rune", lambda: run_command(transcript, commands_dir, "fetch-rune", git_bash_command("scripts/fetch-rune.sh"), timeout_s=300))
        pin = phase("check-rune-pin", lambda: run_command(transcript, commands_dir, "check-rune-pin", git_bash_command("scripts/check-rune-pin.sh"), timeout_s=60))
        setup_failed = fetch is None or pin is None
        if fetch is not None and fetch.exit_code != 0:
            setup_failed = True
            harness_failure = True
            status["harness_errors"].append(f"fetch-rune exited {fetch.exit_code}")
        if pin is not None and pin.exit_code != 0:
            setup_failed = True
            harness_failure = True
            status["harness_errors"].append(f"check-rune-pin exited {pin.exit_code}")
        if setup_failed:
            harness_failure = True
            status["harness_errors"].append("Rune pin setup failed; captures were not run against unverified provenance")

        build = None
        if not setup_failed:
            build = phase(
                "build-cv-app",
                lambda: run_command(transcript, commands_dir, "cargo-build-cv-app", ["cargo", "build", "-p", "cv-app", "--locked"], timeout_s=3600),
            )
        bin_path = ROOT / "target" / "debug" / "cv-app.exe"
        ui_out = ROOT / "target" / "ui-explore" / "windows"
        interactions = None
        editor = None
        if setup_failed:
            pass
        elif build is None:
            harness_failure = True
            status["harness_errors"].append("build-cv-app did not complete; captures were not run against a stale binary")
        elif build.exit_code != 0:
            harness_failure = True
            status["harness_errors"].append(f"build-cv-app exited {build.exit_code}")
        elif not bin_path.exists():
            harness_failure = True
            status["harness_errors"].append(f"expected cv-app binary is missing: {bin_path}")
        else:
            headless = phase(
                "ui-explore-headless",
                lambda: run_command(
                    transcript,
                    commands_dir,
                    "ui-explore-headless",
                    git_bash_command("scripts/ui-explore.sh", "headless"),
                    env_overrides={"CV_EXPLORE_VIDEO": "1"},
                    timeout_s=7200,
                ),
            )
            if headless is not None:
                status["ui_explore_runs"] = parse_runs_tsv(ui_out / "runs.tsv")
                failure_labels = status["ui_explore_runs"].get("failure_labels", [])
                if failure_labels:
                    status["blockers"].append("ui-explore capture failures: " + "; ".join(failure_labels))
                if headless.exit_code != 0:
                    status["blockers"].append(f"ui-explore headless exited {headless.exit_code}; partial captures are retained")

            interactions = phase(
                "native-window-script-passes",
                lambda: run_shell_interactions(transcript, commands_dir, ui_out, bin_path),
            )
            if interactions:
                status["native_window_script"] = {
                    name: {"outcome": report.get("outcome"), "exit_code": report.get("exit_code")}
                    for name, report in interactions.items()
                }
            editor = phase(
                "editor-open-type-save-dirty-close",
                lambda: run_editor_evidence(transcript, commands_dir, ui_out, bin_path),
            )
            if editor:
                status["editor"] = {
                    "outcome": editor.get("outcome"),
                    "exit_code": editor.get("exit_code"),
                    "save_evidence": editor.get("save_evidence"),
                    "dirty_close": editor.get("dirty_close"),
                }
            pack = phase(
                "ui-explore-pack",
                lambda: run_command(transcript, commands_dir, "ui-explore-pack", git_bash_command("scripts/ui-explore.sh", "pack"), timeout_s=600),
            )
            if pack is not None and pack.exit_code != 0:
                status["blockers"].append(f"ui-explore pack exited {pack.exit_code}; direct payload copy is retained")

        gpu_lines = collect_gpu_line(ui_out)
        video_names = read_video_names(metadata_dir)
        rasterizer = {
            "classification": classify_rasterizer(gpu_lines, video_names),
            "gpu_lines": gpu_lines,
            "video_controller_names": video_names,
        }
        status["rasterizer"] = rasterizer
        status["evidence_gaps"] = evidence_gaps(interactions, editor)
        status["blockers"].extend(status["evidence_gaps"])
        if rasterizer["classification"] == "unknown":
            status["blockers"].append("the rasterizer could not be classified from wgpu and Win32_VideoController evidence")
    finally:
        artifact_dir = output_root / f"artifact-{run_key}"
        status["finished_at"] = utc_now()
        status["harness_failed"] = harness_failure
        status["artifact_dir"] = str(artifact_dir)
        write_json(run_dir / "status.json", status)
        transcript.write("run-finish", artifact_dir=str(artifact_dir), harness_failed=harness_failure)
        transcript.close()
        artifact_dir = package_artifacts(run_dir, output_root, status)

    print(f"windows ui evidence artifact: {artifact_dir}")
    if harness_failure:
        print("windows-ui-evidence: harness/setup failure; partial artifact retained", file=sys.stderr)
        return 1
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        default=ROOT / "target" / "windows-ui-evidence",
        help="evidence output root (default: target/windows-ui-evidence)",
    )
    args = parser.parse_args(argv[1:])
    return collect(args.output)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
