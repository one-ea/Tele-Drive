#!/usr/bin/env python3
"""Check desktop IPC invoke() argument names against Tauri command signatures.

Bare #[tauri::command] macros rename parameters to camelCase (or snake_case with
rename_all = "snake_case"). Mock-based UI tests do not validate Tauri IPC keys, so
a snake_case key sent to a camelCase command only fails at runtime. This check
compares every literal invoke('command', { ... }) top-level key in src/main.ts
with the matching Rust parameter names and exits 1 on unknown keys.

Also validates literal calls to commands whose argument object is a simple
identifier containing only `spread` keys by skipping spread-containing literals.
"""

from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TAURI_LIB = ROOT / "src-tauri" / "src" / "lib.rs"
MAIN_TS = ROOT / "src" / "main.ts"


def camel(name: str) -> str:
    parts = name.split("_")
    return parts[0] + "".join(part[:1].upper() + part[1:] for part in parts[1:])


def parse_commands(source: str) -> dict[str, list[str]]:
    lines = source.splitlines()
    commands: dict[str, list[str]] = {}
    i = 0
    while i < len(lines):
        line = lines[i].strip()
        if not line.startswith("#[tauri::command"):
            i += 1
            continue
        attr_text = line
        k = i + 1
        while k < len(lines) and lines[k].strip().startswith("#["):
            attr_text += lines[k].strip()
            k += 1
        fn_line = None
        while k < len(lines):
            if re.search(r"\bfn\s+[a-z0-9_]+\s*\(", lines[k]):
                fn_line = k
                break
            if lines[k].strip() and not lines[k].strip().startswith("#["):
                break
            k += 1
        if fn_line is None:
            i += 1
            continue
        match = re.search(r"\bfn\s+([a-z0-9_]+)\s*\(", lines[fn_line])
        if not match:
            i += 1
            continue
        name = match.group(1)
        buf = lines[fn_line][match.end() :]
        q = fn_line
        while ")" not in buf and q + 1 < len(lines):
            q += 1
            buf += " " + lines[q]
        params_text = buf[: buf.index(")")]
        parts: list[str] = []
        depth = 0
        cur = ""
        for ch in params_text:
            if ch in "<([":
                depth += 1
            elif ch in ">)]":
                depth -= 1
            if ch == "," and depth == 0:
                parts.append(cur.strip())
                cur = ""
            else:
                cur += ch
        if cur.strip():
            parts.append(cur.strip())
        rust_params = []
        for part in parts:
            pm = re.match(r"^(?:mut\s+)?([a-zA-Z0-9_]+)\s*:", part)
            if not pm:
                continue
            pn = pm.group(1)
            if "AppHandle" in part or "tauri::State" in part or "tauri::Window" in part:
                continue
            rust_params.append(pn)
        case = "snake" if "snake_case" in attr_text else "camel"
        commands[name] = [(p if case == "snake" else camel(p)) for p in rust_params]
        i += 1
    return commands


def literal_object(text: str) -> str | None:
    pos = 0
    while pos < len(text) and text[pos].isspace():
        pos += 1
    if pos >= len(text) or text[pos] != "{":
        return ""
    depth = 0
    in_str: str | None = None
    escaped = False
    for j in range(pos, min(len(text), pos + 12000)):
        ch = text[j]
        if in_str is not None:
            if escaped:
                escaped = False
                continue
            if ch == "\\":
                escaped = True
                continue
            if ch == in_str:
                in_str = None
            continue
        if ch in ('"', "'", "`"):
            in_str = ch
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[pos + 1 : j]
    return None


def top_level_keys(body: str) -> list[str] | None:
    if "..." in body:
        return None
    keys: list[str] = []
    i = 0
    n = len(body)
    while i < n:
        while i < n and (body[i].isspace() or body[i] == ","):
            i += 1
        if i >= n:
            break
        km = re.match(r"[a-zA-Z_$][a-zA-Z0-9_$]*", body[i:])
        if not km:
            return None
        key = km.group(0)
        i += len(key)
        while i < n and body[i].isspace():
            i += 1
        keys.append(key)
        if i < n and body[i] == ":":
            i += 1
            depth = 0
            in_str: str | None = None
            escaped = False
            while i < n:
                ch = body[i]
                if in_str is not None:
                    if escaped:
                        escaped = False
                    elif ch == "\\":
                        escaped = True
                    elif ch == in_str:
                        in_str = None
                    i += 1
                    continue
                if ch in ('"', "'", "`"):
                    in_str = ch
                    i += 1
                    continue
                if ch in "{[(":
                    depth += 1
                elif ch in "}])":
                    if ch == "}" and depth == 0:
                        return keys
                    depth -= 1
                if ch == "," and depth == 0:
                    i += 1
                    break
                i += 1
    return keys


def main() -> int:
    commands = parse_commands(TAURI_LIB.read_text(encoding="utf-8"))
    ts = MAIN_TS.read_text(encoding="utf-8")
    problems: list[str] = []
    checked = 0
    pattern = re.compile(r"\binvoke(?:<[\s\S]*?>)?\(\s*['\"]([a-z0-9_]+)['\"]\s*(,\s*)?")
    for match in pattern.finditer(ts):
        cmd = match.group(1)
        if cmd not in commands:
            continue
        body = literal_object(ts[match.end() :])
        if body is None or body == "":
            continue
        keys = top_level_keys(body)
        if keys is None:
            continue
        checked += 1
        expected = set(commands[cmd])
        unknown = [key for key in keys if key not in expected]
        if unknown:
            line = ts[: match.start()].count("\n") + 1
            problems.append(
                f"src/main.ts:{line}: invoke('{cmd}') unknown keys {unknown}; "
                f"expected {sorted(expected)}"
            )
    if problems:
        print("IPC argument key mismatches found:", file=sys.stderr)
        for problem in problems:
            print("  " + problem, file=sys.stderr)
        return 1
    print(
        f"IPC argument keys OK ({checked} literal invoke sites across {len(commands)} Tauri commands checked)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
