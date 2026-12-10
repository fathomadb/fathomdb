#!/usr/bin/env bash
# scripts/release/run-ephemeral-gpu-runner.sh — launch a single-use ephemeral
# GitHub Actions GPU runner for org runner group `fathomdb-gpu-release`
# (labels `gpu,cuda-12`) from an isolated `/tmp` copy of the local runner
# binaries, then verify deregistration and clean up `/tmp` on exit.
#
# Purpose: keep release GPU runner lifecycle to ONE prefix-matchable command
# (`bash scripts/release/run-ephemeral-gpu-runner.sh <vX.Y.Z>`) without
# mutating `/home/coreyt/actions-runner/fathomdb` or chaining ad-hoc shell
# commands.
#
# Usage:
#   bash scripts/release/run-ephemeral-gpu-runner.sh [--dry-run] <vX.Y.Z>
set -euo pipefail

usage() {
  cat <<'USAGE' >&2
Usage:
  bash scripts/release/run-ephemeral-gpu-runner.sh [--dry-run] <vX.Y.Z>

Options:
  --dry-run   Validate arguments, tools, and source runner binaries without
              registering or starting a runner.
USAGE
}

dry_run=0
if [ "${1:-}" = "--dry-run" ]; then
  dry_run=1
  shift
elif [ "${1:-}" = "--help" ] || [ "${1:-}" = "-h" ]; then
  usage
  exit 0
fi

tag="${1:-}"
if [ "$#" -ne 1 ] || ! [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  usage
  exit 2
fi

ver="${tag#v}"
slug="${ver//./-}"
runner_name="fathomdb-gpu-${slug}"
runner_org="${FATHOMDB_GPU_RUNNER_ORG:-fathomadb}"
runner_group="${FATHOMDB_GPU_RUNNER_GROUP:-fathomdb-gpu-release}"
runner_labels="${FATHOMDB_GPU_RUNNER_LABELS:-gpu,cuda-12}"
source_dir="${FATHOMDB_GPU_RUNNER_BIN_DIR:-$HOME/actions-runner/fathomdb}"
work_dir="/tmp/fathomdb-gpu-runner-${slug}"

for tool in gh jq; do
  command -v "$tool" >/dev/null 2>&1 || {
    printf 'run-ephemeral-gpu-runner: required tool not found: %s\n' "$tool" >&2
    exit 1
  }
done

required_entries=(
  bin
  externals
  config.sh
  env.sh
  run.sh
  run-helper.sh.template
  run-helper.cmd.template
  safe_sleep.sh
)
for entry in "${required_entries[@]}"; do
  if [ ! -e "${source_dir}/${entry}" ]; then
    printf 'run-ephemeral-gpu-runner: missing required runner asset: %s/%s\n' "$source_dir" "$entry" >&2
    exit 1
  fi
done

if [ "$dry_run" -eq 1 ]; then
  printf 'run-ephemeral-gpu-runner: dry-run ok (name=%s org=%s group=%s labels=%s work_dir=%s)\n' \
    "$runner_name" "$runner_org" "$runner_group" "$runner_labels" "$work_dir"
  exit 0
fi

cleanup() {
  local rc=$?
  local runner_id
  runner_id="$(gh api "orgs/${runner_org}/actions/runners" \
    --jq ".runners[] | select(.name == \"${runner_name}\") | .id" 2>/dev/null || true)"
  if [ -n "$runner_id" ]; then
    gh api -X DELETE "orgs/${runner_org}/actions/runners/${runner_id}" >/dev/null 2>&1 || true
  fi
  rm -rf "$work_dir"
  exit "$rc"
}
trap cleanup EXIT

rm -rf "$work_dir"
mkdir -p "$work_dir"
for entry in "${required_entries[@]}"; do
  cp -a "${source_dir}/${entry}" "${work_dir}/"
done

token="$(gh api -X POST "orgs/${runner_org}/actions/runners/registration-token" --jq .token)"
(
  cd "$work_dir"
  ./config.sh \
    --unattended \
    --ephemeral \
    --replace \
    --url "https://github.com/${runner_org}" \
    --token "$token" \
    --runnergroup "$runner_group" \
    --name "$runner_name" \
    --labels "$runner_labels" \
    --work _work
  ./run.sh
)
