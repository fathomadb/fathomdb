#!/usr/bin/env python3
"""Validate the governed canonical-operation map and observed SDK surface."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys
from typing import Any

try:
    import tomllib
except ModuleNotFoundError:
    import tomli as tomllib


SCHEMA = "fathomdb.governed-operation-parity/v1"
BINDINGS = ("python", "typescript", "rust")
LOCATORS = {"package", "engine_static", "engine_instance", "admin", "read", "graph"}
RECOVERY_DENYLIST = ["recover", "restore", "repair", "fix", "rebuild"]

# `fathomdb-sdk` members that are not governed operations, matching the members
# the Python and TypeScript oracles exclude (dev/interfaces/rust-sdk.md).
RUST_NON_COMMAND = {
    "engine_instance:attach_subscriber",
    "engine_instance:config",
    "engine_instance:counters",
    "engine_instance:dense_disabled",
    "engine_instance:dense_disabled_reason",
    "engine_instance:drain",
    "engine_instance:enable_telemetry",
    "engine_instance:is_readonly",
    "engine_instance:last_telemetry_query_id",
    "engine_instance:open_report",
    "engine_instance:record_feedback",
    "engine_instance:set_profiling",
    "engine_instance:set_slow_threshold_ms",
    "engine_instance:status",
    "engine_instance:vector_equivalence_refusal_count",
    "engine_instance:vector_retention",
    "admin:configure_runtime",
    "package:embed_batch_cls",
    # Process model lifecycle, not a database command (ADR-0.8.30-explicit-module-model-release).
    "package:release_models",
    "package:search_hints",
    "package:snippet_for",
}
# Closed passive qualification surface; ADR-0.8.29-sdk-qualification-observation.
# Validation is required before classification; attribute/name patterns alone grant nothing.
RUST_QUALIFICATION_DIAGNOSTICS = {
    "engine_static:cuda_pool_observation_for_qualification": {
        "feature": "cuda-pool-observer",
        "signature": "()->Result<String>",
        "forwarder": "Ok(fathomdb_engine::Engine::cuda_pool_observation_for_qualification()?)",
        "engine_feature": "fathomdb-engine/cuda-pool-observer",
    },
    "engine_instance:begin_slice30_observation": {
        "feature": "slice30-observer",
        "signature": "(&self,max_records:usize)->Result<fathomdb_engine::Slice30ObservationGuard>",
        "forwarder": "Ok(self.core.begin_slice30_observation(max_records)?)",
        "engine_feature": "fathomdb-engine/slice30-observer",
    },
}
# Trait impls the SDK `Engine` may carry; anything else (e.g. `Deref`) could
# expose the core engine without a governed operation.
RUST_ENGINE_TRAITS = {"Debug", "Drop"}
RUST_NAMESPACE_FILES = {"read.rs": "read", "graph.rs": "graph", "admin.rs": "admin"}

PARITY_MAP_PATH = "src/conformance/governed-operation-parity.json"
ALLOWLIST_PATH = "src/conformance/governed-surface-allowlist.json"
SURFACE_PIN_PATH = "scripts/governed-surface-pin.json"
PARITY_SCRIPT_PATH = "scripts/check-sdk-surface-parity.py"
CHECKLIST_PATH = "dev/design/cross-cutting-change-checklist.md"
BINDING_SOURCE_PATHS = {
    "python": "src/python/fathomdb/ (and src/rust/crates/fathomdb-py/src/)",
    "typescript": "src/ts/src/ (and src/rust/crates/fathomdb-napi/src/)",
    "rust": "src/rust/crates/fathomdb-sdk/src/",
}


def _failure_remediation(binding: str | None = None) -> str:
    if binding in BINDING_SOURCE_PATHS:
        binding_sources = f"{binding}: {BINDING_SOURCE_PATHS[binding]}"
    else:
        binding_sources = "; ".join(
            f"{name}: {path}" for name, path in BINDING_SOURCE_PATHS.items()
        )
    return (
        "HINT  sdk-surface-parity: inspect and update in lockstep (with HITL sign-off for "
        "governed-surface changes):\n"
        f"        parity map:         {PARITY_MAP_PATH}\n"
        f"        signed allowlist:   {ALLOWLIST_PATH}\n"
        f"        HITL pin:           {SURFACE_PIN_PATH}\n"
        f"        gate constants:     {PARITY_SCRIPT_PATH} "
        "(RUST_NON_COMMAND, RUST_QUALIFICATION_DIAGNOSTICS, RUST_ENGINE_TRAITS, RUST_NAMESPACE_FILES)\n"
        f"        binding sources:    {binding_sources}\n"
        f"        checklist:          {CHECKLIST_PATH}"
    )


class ParityError(ValueError):
    """The canonical map or an observed binding surface is inconsistent."""


def _strings(value: Any, label: str, *, nonempty: bool = False) -> list[str]:
    if not isinstance(value, list) or not all(isinstance(item, str) and item for item in value):
        raise ParityError(f"{label} must be a list of non-empty strings")
    if nonempty and not value:
        raise ParityError(f"{label} must not be empty")
    if len(value) != len(set(value)):
        raise ParityError(f"{label} contains duplicate members")
    return value


def _endpoint(operation: dict[str, Any], binding: str) -> str:
    operation_id = operation.get("id", "<missing>")
    value = operation.get(binding)
    if not isinstance(value, dict):
        raise ParityError(
            f"{operation.get('state', '<missing>')} operation {operation_id} has no {binding} mapping"
        )
    locator = value.get("locator")
    spelling = value.get("spelling")
    if locator not in LOCATORS:
        raise ParityError(
            f"operation {operation_id} {binding} locator {locator!r} is not in {sorted(LOCATORS)}"
        )
    if not isinstance(spelling, str) or not spelling:
        raise ParityError(f"operation {operation_id} {binding} spelling must be non-empty")
    if ":" in spelling:
        raise ParityError(f"operation {operation_id} {binding} spelling must not contain ':'")
    return f"{locator}:{spelling}"


def validate_contract(signed: dict[str, Any], companion: dict[str, Any]) -> None:
    """Validate mapping structure and exact signed-member preservation."""
    if not isinstance(signed, dict) or not isinstance(companion, dict):
        raise ParityError("signed and companion contracts must be JSON objects")
    allowlist = _strings(signed.get("allowlist"), "signed allowlist", nonempty=True)
    denylist = _strings(signed.get("recovery_denylist"), "recovery_denylist")
    if denylist != RECOVERY_DENYLIST:
        raise ParityError(
            f"recovery_denylist must remain exactly {RECOVERY_DENYLIST!r}, got {denylist!r}"
        )
    if companion.get("schema_version") != SCHEMA:
        raise ParityError(f"schema_version must be {SCHEMA!r}")
    operations = companion.get("operations")
    if not isinstance(operations, list) or not operations:
        raise ParityError("operations must be a non-empty list")

    ids: set[str] = set()
    signed_members: list[str] = []
    per_binding: dict[str, dict[str, str]] = {binding: {} for binding in BINDINGS}
    cross_binding: dict[str, str] = {}
    for index, raw in enumerate(operations):
        if not isinstance(raw, dict):
            raise ParityError(f"operations[{index}] must be an object")
        operation_id = raw.get("id")
        if not isinstance(operation_id, str) or not operation_id:
            raise ParityError(f"operations[{index}].id must be a non-empty string")
        if operation_id in ids:
            raise ParityError(f"duplicate canonical operation id {operation_id}")
        ids.add(operation_id)
        state = raw.get("state")
        if state not in {"live", "reserved"}:
            raise ParityError(f"operation {operation_id} has invalid state {state!r}")
        members = _strings(raw.get("signed_members"), f"operation {operation_id} signed_members", nonempty=True)
        signed_members.extend(members)
        for binding in BINDINGS:
            located = _endpoint(raw, binding)
            prior = per_binding[binding].get(located)
            if prior is not None:
                raise ParityError(
                    f"duplicate {binding} locator/spelling {located} for {prior} and {operation_id}"
                )
            per_binding[binding][located] = operation_id
            cross_prior = cross_binding.get(located)
            if cross_prior is not None and cross_prior != operation_id:
                raise ParityError(
                    f"locator/spelling {located} maps across bindings to {cross_prior} and {operation_id}"
                )
            cross_binding[located] = operation_id

    if len(signed_members) != len(set(signed_members)):
        duplicates = sorted({member for member in signed_members if signed_members.count(member) > 1})
        raise ParityError(f"duplicate signed member(s): {', '.join(duplicates)}")
    got = set(signed_members)
    want = set(allowlist)
    if got != want:
        added = sorted(got - want)
        removed = sorted(want - got)
        details = []
        if added:
            details.append(f"ADDED {', '.join(added)}")
        if removed:
            details.append(f"REMOVED {', '.join(removed)}")
        raise ParityError("signed member flattening differs from allowlist: " + "; ".join(details))


def live_canonical_ids(companion: dict[str, Any]) -> set[str]:
    return {
        operation["id"]
        for operation in companion["operations"]
        if operation.get("state") == "live"
    }


def validate_observed(
    companion: dict[str, Any], binding: str, observed: set[str] | list[str]
) -> set[str]:
    """Require one binding's observed commands to equal its live mapping."""
    if binding not in BINDINGS:
        raise ParityError(f"binding must be one of {BINDINGS!r}, got {binding!r}")
    if not isinstance(observed, (set, list)) or not all(
        isinstance(item, str) and item for item in observed
    ):
        raise ParityError("observed surface must be a set/list of non-empty strings")
    observed_set = set(observed)
    expected: dict[str, str] = {}
    reserved: dict[str, str] = {}
    for operation in companion["operations"]:
        located = _endpoint(operation, binding)
        target = expected if operation["state"] == "live" else reserved
        target[located] = operation["id"]
    reserved_hits = sorted(observed_set & set(reserved))
    if reserved_hits:
        located = reserved_hits[0]
        raise ParityError(
            f"{binding} observed reserved operation {reserved[located]} at {located}"
        )
    extra = sorted(observed_set - set(expected))
    missing = sorted(set(expected) - observed_set)
    if extra or missing:
        details = []
        if extra:
            details.append(
                "observed ungoverned command(s): "
                + ", ".join(f"{located} (<ungoverned>)" for located in extra)
            )
        if missing:
            details.append(
                "missing live command(s): "
                + ", ".join(f"{located} ({expected[located]})" for located in missing)
            )
        raise ParityError(f"{binding} " + "; ".join(details))
    return {expected[located] for located in observed_set}


def _blank_literals(source: str) -> str:
    """Replace comments, string and char literals with spaces, keeping offsets."""
    out = list(source)
    i = 0
    n = len(source)
    while i < n:
        if source.startswith("//", i):
            end = source.find("\n", i)
            end = n if end < 0 else end
        elif source.startswith("/*", i):
            end = source.find("*/", i)
            end = n if end < 0 else end + 2
        elif source[i] == '"' or source.startswith('r"', i) or source.startswith('r#"', i):
            if source[i] == "r":
                hashes = len(source[i + 1 :]) - len(source[i + 1 :].lstrip("#"))
                close = '"' + "#" * hashes
                end = source.find(close, i + 2 + hashes)
                end = n if end < 0 else end + len(close)
            else:
                end = i + 1
                while end < n and source[end] != '"':
                    end += 2 if source[end] == "\\" else 1
                end = min(end + 1, n)
        elif re.match(r"'(\\.|[^\\'])'", source[i : i + 4]):
            end = i + len(re.match(r"'(\\.|[^\\'])'", source[i : i + 4]).group(0))
        else:
            i += 1
            continue
        for j in range(i, end):
            if out[j] != "\n":
                out[j] = " "
        i = end
    return "".join(out)


def _block_end(text: str, open_brace: int) -> int:
    depth = 0
    for index in range(open_brace, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return index + 1
    raise ParityError("unbalanced braces in Rust SDK source")


def _strip_cfg_test(text: str) -> str:
    for match in reversed(list(re.finditer(r"#\[cfg\(test\)\]\s*(pub\s+)?mod\s+\w+\s*\{", text))):
        end = _block_end(text, match.end() - 1)
        text = text[: match.start()] + " " * (end - match.start()) + text[end:]
    return text


# ABI literals are blanked before matching; Rust also permits an omitted ABI.
_PUB_FN = re.compile(
    r"(?<![\w)])pub\s+(?:(?:const|async|unsafe|extern(?:\s+\"[^\"]*\")?)\s+)*fn\s+(\w+)"
)
_CORE_ONLY_NAMES = {"Engine", "OpenedEngine", "EmbedderChoice"}


def _core_aliases(text: str) -> set[str]:
    """Local names bound to the core `Engine` by a `use` of `fathomdb_engine`."""
    aliases = {"fathomdb_engine::Engine"}
    for use in re.finditer(r"\buse\s+(?:::)?fathomdb_engine\b([^;]*);", text):
        for name, alias in re.findall(r"\b(Engine|OpenedEngine)\b(?:\s+as\s+(\w+))?", use.group(1)):
            aliases.add(alias or name)
    return aliases


def _refuse_core_leaks(path: Path, text: str) -> None:
    """Refuse type-level routes to the core that a `pub fn` scan cannot see."""
    for item in re.finditer(
        r"(?<![\w)])pub\s+(use|type|extern\s+crate)\s+([^;]+);", text
    ):
        kind, target = item.group(1), " ".join(item.group(2).split())
        if "fathomdb_engine" not in target:
            continue
        if kind != "use":
            raise ParityError(f"pub {kind} naming fathomdb_engine in {path.name}: {target}")
        target = target.removeprefix("::")
        if not target.startswith("fathomdb_engine::"):
            raise ParityError(f"re-export of the fathomdb_engine crate itself in {path.name}: {target}")
        if re.search(r"(::|\{|,)\s*(\*|self\b)", target):
            raise ParityError(f"glob or self re-export {target} in {path.name}")
        leaves = re.findall(r"(?:::|\{|,)\s*(\w+)(?=\s*(?:as\b|,|\}|$))", target)
        leaked = sorted(set(leaves) & _CORE_ONLY_NAMES)
        if leaked:
            raise ParityError(f"re-export of core {', '.join(leaked)} from {target} in {path.name}")
        functions = sorted(name for name in leaves if name[0].islower())
        if functions:
            raise ParityError(
                f"re-export of fathomdb_engine function(s) {', '.join(functions)} in {path.name}; "
                "wrap them as governed SDK functions"
            )
    aliases = _core_aliases(text)
    core = re.compile("|".join(rf"(?<![\w:]){re.escape(a)}\b" for a in sorted(aliases)))
    for fn in _PUB_FN.finditer(text):
        signature = text[fn.end() : text.find("{", fn.end())]
        if core.search(signature):
            raise ParityError(f"core engine type in public fn {fn.group(1)} signature in {path.name}")
    for impl in re.finditer(r"\bimpl\b[^{;]*\{", text):
        if core.search(impl.group(0)):
            raise ParityError(f"impl naming the core engine in {path.name}: {impl.group(0)[:-1].strip()}")
    for tuple_struct in re.finditer(r"\bpub\s+struct\s+Engine\s*\(([^;]*)\)\s*;", text):
        if re.search(r"(?<![\w)])pub\b", tuple_struct.group(1)):
            raise ParityError(f"public field on SDK Engine in {path.name}")
    for struct in re.finditer(r"\bpub\s+struct\s+Engine\s*\{", text):
        body = text[struct.end() : _block_end(text, struct.end() - 1) - 1]
        if re.search(r"(?<![\w)])pub\b", body):
            raise ParityError(f"public field on SDK Engine in {path.name}")
    if path.name == "lib.rs":
        for module in re.finditer(r"(?<![\w)])pub\s+mod\s+(\w+)\s*([;{])", text):
            name, opener = module.group(1), module.group(2)
            if opener == ";" and f"{name}.rs" not in RUST_NAMESPACE_FILES:
                raise ParityError(f"pub mod {name} in lib.rs is not a governed namespace")
            if opener == "{":
                body = text[module.end() : _block_end(text, module.end() - 1) - 1]
                if body.strip():
                    raise ParityError(f"pub mod {name} in lib.rs must be empty")


def _outer_rust_attributes(masked: str, raw: str, offset: int) -> list[str]:
    """Read contiguous real attributes; preserve feature-string bytes, ignoring comments."""
    attributes = []
    end = offset
    while True:
        while end and masked[end - 1].isspace():
            end -= 1
        if not end or masked[end - 1] != "]":
            return attributes
        start, depth = end - 1, 1
        while start and depth:
            start -= 1
            depth += (masked[start] == "]") - (masked[start] == "[")
        if depth or not start or masked[start - 1] != "#":
            raise ParityError("unparsed qualification diagnostic attribute")
        attributes.append(raw[start - 1:end])
        end = start - 1


def _validate_rust_diagnostic(
    located: str, path: Path, raw: str, masked: str, offset: int, direct: bool
) -> None:
    """Require the single approved passive forwarder, not an arbitrary gated method."""
    specification = RUST_QUALIFICATION_DIAGNOSTICS[located]
    attributes = _outer_rust_attributes(masked, raw, offset)
    feature = re.escape(specification["feature"])
    gate = rf'#\s*\[\s*cfg\s*\(\s*feature\s*=\s*"{feature}"\s*\)\s*\]'
    hidden = r"#\s*\[\s*doc\s*\(\s*hidden\s*\)\s*\]"
    if (not direct or path.name != "engine.rs" or len(attributes) != 2
            or sum(re.fullmatch(gate, value) is not None for value in attributes) != 1
            or sum(re.fullmatch(hidden, value) is not None for value in attributes) != 1):
        raise ParityError(f"qualification diagnostic {located} requires exact feature/doc-hidden declaration")
    function = _PUB_FN.match(masked, offset)
    if function is None:
        raise ParityError(f"unparsed qualification diagnostic {located}")
    opening = masked.find("{", function.end())
    def compact(value):
        return re.sub(r"\s+", "", value)
    if (compact(function.group()) != "pubfn" + located.split(":", 1)[1]
            or opening < 0
            or compact(masked[function.end():opening]).replace(",)->", ")->", 1) != specification["signature"]
            or compact(masked[opening + 1:_block_end(masked, opening) - 1]) != specification["forwarder"]):
        raise ParityError(f"qualification diagnostic {located} must preserve exact signature/core forwarding")


def _read_diagnostic_manifest(path: Path) -> dict[str, Any]:
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ParityError(f"qualification diagnostic Cargo contract: {error}") from error


def _resolve_sdk_dependency(
    crate: Path, cargo: dict[str, Any], alias: str, declaration: Any
) -> tuple[str, list[Any]]:
    """Resolve inherited package identity before any package-specific classification."""
    specifications = [declaration]
    effective = declaration
    if isinstance(declaration, dict) and "workspace" in declaration:
        if declaration["workspace"] is not True or set(declaration) - {"workspace", "features", "optional"}:
            raise ParityError("unsupported SDK workspace dependency override")
        package_metadata = cargo.get("package", {})
        if not isinstance(package_metadata, dict) or "workspace" in package_metadata:
            raise ParityError("explicit SDK workspace routing is unsupported")
        effective = None
        for parent in crate.parents:
            candidate = parent / "Cargo.toml"
            if not candidate.is_file():
                continue
            ancestor = _read_diagnostic_manifest(candidate)
            if "workspace" not in ancestor:
                continue
            workspace = ancestor["workspace"]
            if not isinstance(workspace, dict) or not isinstance(workspace.get("dependencies", {}), dict):
                raise ParityError("unsupported SDK workspace dependency declaration")
            effective = workspace.get("dependencies", {}).get(alias)
            break
        if effective is None or isinstance(effective, dict) and "workspace" in effective:
            raise ParityError("SDK workspace dependency cannot be resolved")
        specifications.append(effective)
    if isinstance(effective, str):
        return alias, specifications
    if not isinstance(effective, dict):
        raise ParityError("unsupported SDK dependency declaration")
    package = effective.get("package", alias)
    if not isinstance(package, str) or not package:
        raise ParityError("unsupported SDK dependency package identity")
    return package, specifications


def _validate_engine_dependency_features(crate: Path, cargo: dict[str, Any]) -> None:
    """Classify resolved dependencies, then reject unsupported engine activation."""
    sections = [cargo]
    targets = cargo.get("target", {})
    if not isinstance(targets, dict) or not all(isinstance(value, dict) for value in targets.values()):
        raise ParityError("unsupported SDK target dependency contract")
    sections.extend(targets.values())
    for section in sections:
        for category in ("dependencies", "dev-dependencies", "build-dependencies"):
            declarations = section.get(category, {})
            if not isinstance(declarations, dict):
                raise ParityError("unsupported SDK dependency table")
            for alias, declaration in declarations.items():
                package, specifications = _resolve_sdk_dependency(crate, cargo, alias, declaration)
                if alias != "fathomdb-engine" and package != "fathomdb-engine":
                    continue
                if alias != "fathomdb-engine" or package != "fathomdb-engine":
                    raise ParityError("renamed SDK engine dependencies are unsupported")
                for specification in specifications:
                    if isinstance(specification, str):
                        continue
                    if not isinstance(specification, dict):
                        raise ParityError("unsupported SDK engine dependency declaration")
                    if specification.get("package", "fathomdb-engine") != "fathomdb-engine" or specification.get("optional", False):
                        raise ParityError("unsupported SDK engine dependency activation")
                    flags = specification.get("features", [])
                    if not isinstance(flags, list) or not all(isinstance(flag, str) for flag in flags):
                        raise ParityError("SDK engine dependency features must be a list of strings")
                    if flags:
                        raise ParityError("eager SDK engine dependency features are unsupported; use reviewed SDK feature forwarding")


def _diagnostic_feature_edge(edge: str) -> str:
    """Normalize weak forwarding for rejection only, never for catalog authorization."""
    if not edge or edge.count("/") > 1:
        raise ParityError("unsupported SDK feature activation edge")
    if "/" not in edge:
        if "?" in edge:
            raise ParityError("unsupported SDK feature activation edge")
        return edge
    dependency, feature = edge.split("/", 1)
    dependency = dependency.removesuffix("?")
    if not dependency or not feature or "?" in dependency or "?" in feature:
        raise ParityError("unsupported SDK feature activation edge")
    return dependency + "/" + feature


def _validate_rust_diagnostic_features(crate: Path, observed: set[str]) -> None:
    """Keep diagnostic activation isolated from default/other SDK capabilities."""
    manifest = crate / "Cargo.toml"
    if not manifest.is_file():
        if observed:
            raise ParityError("qualification diagnostic Cargo feature contract is missing")
        return
    cargo = _read_diagnostic_manifest(manifest)
    features = cargo.get("features", {})
    if not isinstance(features, dict):
        raise ParityError("SDK features must be a table")
    declared = {name for name, spec in RUST_QUALIFICATION_DIAGNOSTICS.items()
                if spec["feature"] in features}
    if observed != declared:
        raise ParityError("qualification diagnostic feature/member closure differs from the exact catalog")
    if not declared:
        return
    _validate_engine_dependency_features(crate, cargo)
    if any(not isinstance(values, list) or not all(isinstance(edge, str) for edge in values)
           for values in features.values()):
        raise ParityError("SDK feature forwarding must be lists of strings")
    for values in features.values():
        if any(_diagnostic_feature_edge(edge).rsplit("/", 1)[-1] in {"test-hooks", "operator"} for edge in values):
            raise ParityError("SDK qualification cannot forward test-hooks/operator")
    for name in declared:
        spec = RUST_QUALIFICATION_DIAGNOSTICS[name]
        feature, forwarding = spec["feature"], spec["engine_feature"]
        if features[feature] != [forwarding]:
            raise ParityError(f"qualification feature {feature} must forward only {forwarding}")
        for origin in features:
            if origin == feature:
                continue
            pending, visited = [origin], set()
            while pending:
                current = pending.pop()
                if current in visited:
                    continue
                visited.add(current)
                for edge in features.get(current, []):
                    normalized = _diagnostic_feature_edge(edge)
                    if normalized in {feature, forwarding}:
                        raise ParityError(f"SDK feature {origin} activates qualification-only {feature}")
                    if edge in features:
                        pending.append(edge)


def observe_rust_sdk(crate: Path) -> set[str]:
    """Observe `fathomdb-sdk` governed members from its source tree.

    Engine members are every `pub fn` in any `impl Engine` block; namespace
    members are top-level `pub fn` in `read.rs`, `graph.rs` and `admin.rs`;
    every other top-level `pub fn` counts as a package root member (fail
    closed). `pub(crate)` items, `#[cfg(test)]` modules and methods of other
    types are not surface. Unapproved trait impls for `Engine`, public
    `Engine` fields, glob or core-`Engine` re-exports of `fathomdb_engine`, and
    `pub mod`s other than the namespaces (or an empty doc module) are refused.
    Re-exported data types are pinned by the crate's consumer test instead.
    """
    src = crate / "src"
    files = sorted(src.rglob("*.rs"))
    if not files:
        raise ParityError(f"no Rust sources under {src}")
    observed: set[str] = set()
    diagnostics: set[str] = set()
    for path in files:
        raw = path.read_text(encoding="utf-8")
        text = _strip_cfg_test(_blank_literals(raw))
        _refuse_core_leaks(path, text)
        impl_spans: list[tuple[int, int]] = []
        for match in re.finditer(r"\bimpl\b(?:\s*<[^{]*?>)?\s+([^{;]+?)\s*\{", text):
            header = " ".join(match.group(1).split())
            end = _block_end(text, match.end() - 1)
            impl_spans.append((match.start(), end))
            trait, _, target = header.partition(" for ")
            target = target or trait
            if re.search(r"(^|::)Engine$", target.strip()):
                if _:
                    trait_name = re.sub(r"<.*", "", trait.strip()).split("::")[-1]
                    if trait_name not in RUST_ENGINE_TRAITS:
                        raise ParityError(
                            f"trait impl {trait.strip()} for Engine in {path.name} is not an approved SDK surface"
                        )
                    continue
                body = text[match.end() : end - 1]
                for fn in _PUB_FN.finditer(body):
                    signature = body[fn.end() : body.find("{", fn.end())]
                    locator = "engine_instance" if "self" in signature else "engine_static"
                    located = f"{locator}:{fn.group(1)}"
                    if located in RUST_QUALIFICATION_DIAGNOSTICS:
                        if located in diagnostics:
                            raise ParityError(f"duplicate qualification diagnostic {located}")
                        direct = (text[:match.start()].count("{") == text[:match.start()].count("}")
                                  and body[:fn.start()].count("{") == body[:fn.start()].count("}"))
                        _validate_rust_diagnostic(located, path, raw, text,
                                                  match.end() + fn.start(), direct)
                        diagnostics.add(located)
                    else:
                        observed.add(located)
        locator = RUST_NAMESPACE_FILES.get(path.name, "package")
        for fn in _PUB_FN.finditer(text):
            if any(start <= fn.start() < end for start, end in impl_spans):
                continue
            observed.add(f"{locator}:{fn.group(1)}")
    _validate_rust_diagnostic_features(crate, diagnostics)
    return observed - RUST_NON_COMMAND


def _load(path: Path) -> dict[str, Any]:
    try:
        with path.open(encoding="utf-8") as handle:
            value = json.load(handle)
    except (OSError, json.JSONDecodeError) as error:
        raise ParityError(f"cannot load {path}: {error}") from error
    if not isinstance(value, dict):
        raise ParityError(f"{path} must contain a JSON object")
    return value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--signed", type=Path, default=Path("src/conformance/governed-surface-allowlist.json")
    )
    parser.add_argument(
        "--companion", type=Path, default=Path("src/conformance/governed-operation-parity.json")
    )
    parser.add_argument("--binding", choices=BINDINGS)
    parser.add_argument("--observed-json")
    parser.add_argument(
        "--rust-crate", type=Path, help="observe the rust binding from a fathomdb-sdk crate"
    )
    args = parser.parse_args(argv)
    try:
        signed = _load(args.signed)
        companion = _load(args.companion)
        validate_contract(signed, companion)
        if args.binding is None:
            if args.observed_json is not None:
                raise ParityError("--observed-json requires --binding")
            print(
                "ok    sdk-surface-parity: companion preserves "
                f"{len(signed['allowlist'])} signed members / "
                f"{len(live_canonical_ids(companion))} live canonical operations"
            )
            return 0
        if args.rust_crate is not None:
            if args.binding != "rust" or args.observed_json is not None:
                raise ParityError("--rust-crate requires --binding rust and no --observed-json")
            observed = observe_rust_sdk(args.rust_crate)
        elif args.observed_json is None:
            raise ParityError("--binding requires --observed-json or --rust-crate")
        else:
            try:
                observed = json.loads(args.observed_json)
            except json.JSONDecodeError as error:
                raise ParityError(f"observed JSON is invalid: {error}") from error
        canonical = validate_observed(companion, args.binding, observed)
        expected = live_canonical_ids(companion)
        if canonical != expected:
            raise ParityError(
                f"{args.binding} canonical set differs: got {sorted(canonical)!r}, "
                f"expected {sorted(expected)!r}"
            )
        print(
            f"ok    sdk-surface-parity: {args.binding} "
            f"{len(canonical)}/{len(expected)} live canonical operations"
        )
        return 0
    except ParityError as error:
        print(f"FAIL  sdk-surface-parity: {error}", file=sys.stderr)
        print(_failure_remediation(args.binding), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
