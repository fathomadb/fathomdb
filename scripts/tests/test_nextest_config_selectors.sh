#!/usr/bin/env bash
# Contract checks for .config/nextest.toml override selectors (0.8.36 Slice 20).
# Verifies every binary(...) selector resolves to a real workspace test target
# and every test(...) selector matches >= 1 statically discovered Rust test path.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

python3 - "$REPO_ROOT" <<'PY'
from __future__ import annotations

import pathlib
import re
import sys

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python 3.10 fallback
    import tomli as tomllib  # type: ignore[import-not-found,no-redef]

repo_root = pathlib.Path(sys.argv[1]).resolve()
sys.path.insert(0, str(repo_root / "scripts" / "lib"))
import test_targets  # noqa: E402

BINARY_RE = re.compile(r"\bbinary\(([^)]+)\)")
TEST_RE = re.compile(r"\btest\(([^)]+)\)")
MOD_OPEN_RE = re.compile(r"\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{")
FN_NAME_RE = re.compile(r"\b(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>]*>)?\s*\(")
TEST_ATTR_RE = re.compile(r"#\[\s*(?:[A-Za-z0-9_]+::)*test(?:\s*\([^]]*\))?\s*\]")


def strip_rust_comments(text: str) -> str:
    """Strip comments and blank out string/char literal interiors while preserving newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        # Line comment
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        # Block comment (supports nesting)
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
            continue
        # Raw string: r"...", r#"..."#, br#"..."#, cr#"..."#
        raw_r = -1
        if ch == "r" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            raw_r = i
        elif (
            ch in ("b", "c")
            and i + 1 < n
            and text[i + 1] == "r"
            and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"))
        ):
            raw_r = i + 1
        if raw_r != -1 and raw_r + 1 < n and text[raw_r + 1] in ('"', "#"):
            j = raw_r + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                out.append('""')
                i = j + 1
                end_seq = '"' + ("#" * hashes)
                end_idx = text.find(end_seq, i)
                if end_idx == -1:
                    out.append("\n" * text[i:].count("\n"))
                    break
                out.append("\n" * text[i:end_idx].count("\n"))
                i = end_idx + len(end_seq)
                continue
        # Normal / byte / C string literal
        if ch == '"':
            out.append('""')
            i += 1
            while i < n:
                c = text[i]
                i += 1
                if c == "\\" and i < n:
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
                elif c == "\n":
                    out.append("\n")
                elif c == '"':
                    break
            continue
        # Char / byte-char literal ('x', '\n', '\x7f', '\u{1234}'); do not match lifetimes ('a)
        if ch == "'":
            if i + 2 < n and text[i + 1] == "\\":
                # Escaped char literal ends at closing quote on same line
                j = i + 2
                if j < n:
                    j += 1
                while j < n and text[j] not in ("'", "\n"):
                    j += 1
                if j < n and text[j] == "'":
                    out.append("''")
                    i = j + 1
                    continue
            elif i + 2 < n and text[i + 1] not in ("'", "\n") and text[i + 2] == "'":
                out.append("''")
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def base_module_parts(crate_dir: pathlib.Path, rs_path: pathlib.Path) -> list[str]:
    rel = rs_path.relative_to(crate_dir)
    parts = list(rel.parts)
    if not parts:
        return []
    root_kind = parts[0]
    rest = parts[1:]
    if root_kind == "src":
        if rest in (["lib.rs"], ["main.rs"]):
            return []
        if rest[-1] == "mod.rs":
            return rest[:-1]
        return [*rest[:-1], pathlib.Path(rest[-1]).stem]
    if root_kind == "tests":
        if len(rest) == 1:
            return []
        # Grouped crate tests/<group>/main.rs or tests/<group>/<mod>.rs
        sub = rest[1:]
        if sub == ["main.rs"]:
            return []
        if sub[-1] == "mod.rs":
            return sub[:-1]
        return [*sub[:-1], pathlib.Path(sub[-1]).stem]
    return []


def extract_test_paths(crate_dir: pathlib.Path, rs_path: pathlib.Path) -> list[str]:
    raw = rs_path.read_text(encoding="utf-8", errors="replace")
    cleaned = strip_rust_comments(raw)
    base = base_module_parts(crate_dir, rs_path)

    # Walk tokens/lines tracking brace depth and nested `mod name { ... }`.
    paths: list[str] = []
    mod_stack: list[tuple[str, int]] = []
    brace_depth = 0
    pending_test_attr = False

    for line in cleaned.splitlines():
        # Pop closed modules before inspecting declarations on this line
        if TEST_ATTR_RE.search(line):
            pending_test_attr = True

        # Check for inline `mod foo {`
        m_mod = MOD_OPEN_RE.search(line)
        if m_mod is not None:
            mod_name = m_mod.group(1)
            # Record depth after opening brace of this mod
            open_idx = m_mod.end() - 1
            depth_before = brace_depth + line[:open_idx].count("{") - line[:open_idx].count("}")
            mod_stack.append((mod_name, depth_before + 1))

        if pending_test_attr:
            m_fn = FN_NAME_RE.search(line)
            if m_fn is not None:
                fn_name = m_fn.group(1)
                full_parts = [*base, *(name for name, _ in mod_stack), fn_name]
                paths.append("::".join(full_parts))
                pending_test_attr = False

        brace_depth += line.count("{") - line.count("}")
        while mod_stack and brace_depth < mod_stack[-1][1]:
            mod_stack.pop()

    return paths


def collect_workspace_inventory(root: pathlib.Path) -> tuple[set[str], list[str]]:
    crates = test_targets.read_workspace(root)
    binaries: set[str] = set()
    test_paths: list[str] = []
    for crate in crates:
        for target in crate.targets:
            binaries.add(target.name)
        for subdir in ("src", "tests"):
            base_dir = crate.directory / subdir
            if not base_dir.is_dir():
                continue
            for rs_path in sorted(base_dir.rglob("*.rs")):
                if subdir == "tests":
                    rel_parts = rs_path.relative_to(base_dir).parts
                    if rel_parts and rel_parts[0] in ("support", "fixtures"):
                        continue
                test_paths.extend(extract_test_paths(crate.directory, rs_path))
    return binaries, test_paths


def check_nextest_config(
    doc: dict[str, object], binaries: set[str], test_paths: list[str]
) -> list[str]:
    failures: list[str] = []
    profiles = doc.get("profile")
    if not isinstance(profiles, dict):
        return ["missing [profile] table in .config/nextest.toml"]
    seen_selectors = 0
    for profile_name, profile_cfg in profiles.items():
        if not isinstance(profile_cfg, dict):
            continue
        overrides = profile_cfg.get("overrides") or []
        if not isinstance(overrides, list):
            continue
        for idx, ov in enumerate(overrides):
            if not isinstance(ov, dict):
                continue
            flt = ov.get("filter")
            if not isinstance(flt, str):
                continue
            for bin_name in BINARY_RE.findall(flt):
                seen_selectors += 1
                name = bin_name.strip()
                if name not in binaries:
                    failures.append(
                        f"profile.{profile_name}.overrides[{idx}]: dead binary({name})"
                    )
            for needle in TEST_RE.findall(flt):
                seen_selectors += 1
                needle = needle.strip()
                if not any(needle in path for path in test_paths):
                    failures.append(
                        f"profile.{profile_name}.overrides[{idx}]: dead test({needle})"
                    )
    if seen_selectors == 0:
        failures.append("no binary(...) or test(...) selectors parsed from nextest config")
    return failures


binaries, test_paths = collect_workspace_inventory(repo_root)

# 1. Self-tests: lexer handles char/string literals without skewing brace_depth or synthesizing phantom tests,
# and dead selectors fail closed.
sample_src = """
mod real_mod {
    const QUOTE: char = '"';
    const LBRACE: char = '{';
    const RBRACE: char = '}';
    const RAW: &str = r#"
        #[test]
        fn phantom_inside_raw_string() {}
        }}}
    "#;
    fn helper<'a>(_s: &'a str) -> &'a str { "}}}" }

    #[test]
    fn real_test_after_literals() {}
}
"""
cleaned_sample = strip_rust_comments(sample_src)
sample_depth = cleaned_sample.count("{") - cleaned_sample.count("}")
assert sample_depth == 0, f"lexer brace_depth skewed on literals: {sample_depth}"
assert "phantom_inside_raw_string" not in cleaned_sample, "raw string interior leaked into cleaned source"
assert "'a" in cleaned_sample, "lifetime token was corrupted by char-literal handling"

# Check brace balance across every scanned workspace Rust file
for crate in test_targets.read_workspace(repo_root):
    for subdir in ("src", "tests"):
        base_dir = crate.directory / subdir
        if not base_dir.is_dir():
            continue
        for rs_path in sorted(base_dir.rglob("*.rs")):
            cleaned = strip_rust_comments(rs_path.read_text(encoding="utf-8", errors="replace"))
            depth = cleaned.count("{") - cleaned.count("}")
            assert depth == 0, (
                f"unbalanced cleaned brace_depth={depth} in {rs_path.relative_to(repo_root)}"
            )

bad_doc = tomllib.loads(
    """
[[profile.default.overrides]]
filter = 'binary(nonexistent_test_bin) | test(low_core) | test(tc29) | test(tc72)'
"""
)
bad_failures = check_nextest_config(bad_doc, binaries, test_paths)
for expected in (
    "dead binary(nonexistent_test_bin)",
    "dead test(low_core)",
    "dead test(tc29)",
    "dead test(tc72)",
):
    assert any(expected in f for f in bad_failures), (
        f"negative self-test missed {expected!r}; got {bad_failures}"
    )

# 2. Live .config/nextest.toml check.
nextest_path = repo_root / ".config" / "nextest.toml"
live_doc = tomllib.loads(nextest_path.read_text(encoding="utf-8"))
live_failures = check_nextest_config(live_doc, binaries, test_paths)
if live_failures:
    for failure in live_failures:
        print(f"FAIL nextest-selectors: {failure}", file=sys.stderr)
    sys.exit(1)

print(
    f"PASS test_nextest_config_selectors ({len(binaries)} binaries, {len(test_paths)} static test paths)"
)
PY
