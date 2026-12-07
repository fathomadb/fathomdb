#!/usr/bin/env bash
# Type-check all language surfaces.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/agent-output.sh
. "$SCRIPT_DIR/lib/agent-output.sh"
cd_repo_root

# Python preflight: use the project's exact pinned version before running Rust
# checks, so local prework fails fast on version drift or an absent type
# checker instead of spending time on cargo check first.
readonly PYRIGHT_VERSION="1.1.410"
pyright_bin=""
if [ -x .venv/bin/pyright ]; then
  pyright_bin=".venv/bin/pyright"
elif command -v pyright >/dev/null 2>&1; then
  pyright_bin="$(command -v pyright)"
fi

if [ -z "$pyright_bin" ]; then
  printf 'FAIL typecheck-python: Pyright %s is required but not installed. Run scripts/bootstrap.sh in a clean non-worktree checkout.\n' "$PYRIGHT_VERSION" >&2
  exit 1
fi

if ! pyright_version_output="$("$pyright_bin" --version 2>&1)"; then
  printf 'FAIL typecheck-python: could not read the installed Pyright version. Run scripts/bootstrap.sh in a clean non-worktree checkout.\n' >&2
  exit 1
fi

# Pyright's canonical version line comes first; later lines may be update
# notices, but must not be allowed to mask an incompatible first line.
pyright_version_line="${pyright_version_output%%$'\n'*}"

if [ "$pyright_version_line" != "pyright $PYRIGHT_VERSION" ]; then
  printf 'FAIL typecheck-python: Pyright %s is required; selected %s. Run scripts/bootstrap.sh in a clean non-worktree checkout.\n' "$PYRIGHT_VERSION" "$pyright_version_output" >&2
  exit 1
fi

# Rust: cargo check is the type-only gate (clippy already does this in lint, but check is cheaper).
run_capped typecheck-rust cargo check --workspace --quiet

# `cargo check --workspace` above checks only lib+bins and unifies features
# across the workspace, so it misses engine test targets whose cfg drifts from
# a debug-only or feature-gated `Engine` hook. Pin the default-feature debug
# test build and the release-profile (debug_assertions off) test build.
# RUSTFLAGS appends to the caller's flags rather than overwriting them, so an
# invoking harness's own -D/-A flags survive. Isolate the `-Dwarnings` checks
# into a gitignored subdirectory under `target/` so their distinct RUSTFLAGS
# do not invalidate the main incremental cache or dirty `git status`.
_typecheck_base_target="${CARGO_TARGET_DIR:-$PWD/target}"
_typecheck_warnings_target="${_typecheck_base_target%/}/typecheck-warnings"

run_capped typecheck-rust-engine-default-tests \
  env CARGO_TARGET_DIR="$_typecheck_warnings_target" RUSTFLAGS="${RUSTFLAGS:-} -Dwarnings" \
  cargo check -p fathomdb-engine --all-targets

run_capped typecheck-rust-engine-release-tests \
  env CARGO_TARGET_DIR="$_typecheck_warnings_target" RUSTFLAGS="${RUSTFLAGS:-} -Dwarnings" \
  cargo check --release -p fathomdb-engine --lib --tests

# The release-profile check above uses default features, which misses
# debug-only `Engine::*_for_test` hooks that a `test-hooks`/`operator`-gated
# test file calls unconditionally (C-4: slice40_projection_completion.rs,
# slice40_projection_generation_races.rs, pr2b_mean_recompute.rs all failed
# this exact way — debug_assertions is off under --release, so the hook
# disappears but the calling test cfg didn't require it). Pin the combined
# feature set that surfaced the break.
run_capped typecheck-rust-engine-release-test-hooks-tests \
  env CARGO_TARGET_DIR="$_typecheck_warnings_target" RUSTFLAGS="${RUSTFLAGS:-} -Dwarnings" \
  cargo check --release -p fathomdb-engine --lib --tests --features test-hooks,operator

# Standalone release smoke fixture (not a workspace member) must stay in sync
# with fathomdb-sdk's public structs so post-publish-smoke (crates-sdk) never
# fails after tagging.
run_capped typecheck-rust-release-smoke-sdk \
  bash "$SCRIPT_DIR/check-release-smoke-sdk-compile.sh"

# Slice 45 Item 5: typecheck fuzz/ targets in an isolated temp manifest dir and
# isolated CARGO_TARGET_DIR so fuzz/Cargo.lock and fuzz/target/ are never
# created in the checkout. Pass --offline outside AGENT_CI_LIVE=1 and skip
# gracefully outside CI if libfuzzer-sys/arbitrary are absent from local cache.
if [ -f "$PWD/fuzz/Cargo.toml" ] && [ -d "$PWD/fuzz/fuzz_targets" ]; then
  _fuzz_typecheck_dir="$(mktemp -d)"
  _cleanup_fuzz_typecheck_dir() {
    rm -rf "$_fuzz_typecheck_dir"
  }
  trap _cleanup_fuzz_typecheck_dir EXIT
  cp -R "$PWD/fuzz/fuzz_targets" "$_fuzz_typecheck_dir/fuzz_targets"
  [ -f "$PWD/Cargo.lock" ] && cp "$PWD/Cargo.lock" "$_fuzz_typecheck_dir/Cargo.lock"
  python3 - "$PWD/fuzz/Cargo.toml" "$_fuzz_typecheck_dir/Cargo.toml" "$PWD" <<'PY'
from pathlib import Path
import sys

src, dst, repo_root = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
text = src.read_text(encoding="utf-8")
text = text.replace('path = "../src/rust/', f'path = "{repo_root}/src/rust/')
dst.write_text(text, encoding="utf-8")
PY
  _fuzz_target_dir="${_typecheck_base_target%/}/typecheck-fuzz"
  if [ "${AGENT_CI_LIVE:-0}" = "1" ]; then
    run_capped typecheck-rust-fuzz \
      env CARGO_TARGET_DIR="$_fuzz_target_dir" RUSTFLAGS="${RUSTFLAGS:-} -Dwarnings" \
      cargo check --manifest-path "$_fuzz_typecheck_dir/Cargo.toml" --bins
  else
    _cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    if compgen -G "$_cargo_home/registry/src/*/libfuzzer-sys-*" >/dev/null 2>&1 \
      && compgen -G "$_cargo_home/registry/src/*/arbitrary-*" >/dev/null 2>&1; then
      run_capped typecheck-rust-fuzz \
        env CARGO_TARGET_DIR="$_fuzz_target_dir" RUSTFLAGS="${RUSTFLAGS:-} -Dwarnings" \
        cargo check --offline --manifest-path "$_fuzz_typecheck_dir/Cargo.toml" --bins
    else
      skip_notice typecheck-rust-fuzz "libfuzzer-sys or arbitrary not in local Cargo cache"
    fi
  fi
  rm -rf "$_fuzz_typecheck_dir"
  trap - EXIT
fi

run_capped typecheck-python "$pyright_bin" -p src/python

# TypeScript: tsc --noEmit if installed
if [ -d src/ts/node_modules ]; then
  run_capped typecheck-ts bash -c 'cd src/ts && npm run --silent typecheck'
else
  skip_notice typecheck-ts "src/ts/node_modules not installed"
fi
