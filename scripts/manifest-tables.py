#!/usr/bin/env python3
"""Verbatim named-table surgery for the fixture manifest rewrite scripts.

`tomllib` loses comments and ordering, while the rewrite scripts must carry
hand-maintained pin tables forward byte-for-byte. This is a line lexer for the
manifest's generated subset: table headers alone on a line, with no multiline
basic strings. A named table owns its nested `[table.*]` tables.
"""

from __future__ import annotations

import sys
from pathlib import Path


def table_header(line: str) -> str | None:
    stripped = line.strip()
    if stripped.startswith("["):
        return stripped
    return None


def owned_header(header: str, name: str) -> bool:
    return header == f"[{name}]" or header.startswith(f"[{name}.")


def extract_table(text: str, name: str) -> str:
    lines: list[str] = []
    inside = False
    for line in text.splitlines(keepends=True):
        header = table_header(line)
        if header is not None:
            if owned_header(header, name):
                inside = True
            elif inside:
                break
            else:
                continue
        if inside:
            lines.append(line)

    while lines and not lines[-1].strip():
        lines.pop()
    if not lines:
        return ""
    return "".join(lines).rstrip("\n") + "\n"


def remove_table(text: str, name: str) -> str:
    lines: list[str] = []
    skipping = False
    for line in text.splitlines(keepends=True):
        header = table_header(line)
        if header is not None:
            skipping = owned_header(header, name)
        if not skipping:
            lines.append(line)
    return "".join(lines)


def usage() -> str:
    return "usage: manifest-tables.py extract|remove <manifest> <table> [<table> …]"


def main(argv: list[str]) -> int:
    if len(argv) < 4 or argv[1] not in {"extract", "remove"}:
        print(usage(), file=sys.stderr)
        return 2

    mode = argv[1]
    path = Path(argv[2])
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        print(f"manifest-tables: cannot read {path}: {error}", file=sys.stderr)
        return 1

    names = argv[3:]
    if mode == "extract":
        parts = [part for name in names if (part := extract_table(text, name))]
        if parts:
            sys.stdout.write("\n\n".join(part.rstrip("\n") for part in parts) + "\n")
        return 0

    for name in names:
        text = remove_table(text, name)
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
