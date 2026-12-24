#!/usr/bin/env bash
# Build and validate the pinned manylinux_2_28 x86_64 CLI builder image used by
# release.yml's `build-cli-release` x86_64-unknown-linux-gnu row (ADR-0.8.39 #114).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

CLI_MANYLINUX_IMAGE='fathomdb-cli-manylinux:2_28-x86_64'
CLI_MANYLINUX_PLATFORM='linux/amd64'
CLI_MANYLINUX_DOCKERFILE='scripts/release/Dockerfile.cli-manylinux-x86_64'
CLI_RUST_VERSION='1.95.0'
CLI_GCC_TOOLSET='gcc-toolset-13'
CLI_GCC_VERSION='13.3.1'
CLI_GCC_RPM='gcc-toolset-13-gcc-13.3.1-2.2.el8_10.x86_64'
CLI_GXX_RPM='gcc-toolset-13-gcc-c++-13.3.1-2.2.el8_10.x86_64'
CLI_RUSTUP_INIT_URL='https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-unknown-linux-gnu/rustup-init'
CLI_RUSTUP_INIT_SHA256='4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10'

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    printf 'provision-cli-manylinux-x86_64: required command not found: %s\n' "$1" >&2
    exit 1
  fi
}

validate_image() {
  docker run --rm --network none --platform "$CLI_MANYLINUX_PLATFORM" \
    -e "CLI_RUST_VERSION=$CLI_RUST_VERSION" \
    -e "CLI_GCC_VERSION=$CLI_GCC_VERSION" \
    "$CLI_MANYLINUX_IMAGE" sh -ceu '
    rustc --version | grep -F "rustc $CLI_RUST_VERSION"
    cargo --version
    "$CC" --version | grep -F "$CLI_GCC_VERSION"
    "$CXX" --version | grep -F "$CLI_GCC_VERSION"
  '
}

for command in curl docker sha256sum; do
  require_command "$command"
done
if ! docker info >/dev/null 2>&1; then
  printf 'provision-cli-manylinux-x86_64: Docker must be available on this runner\n' >&2
  exit 1
fi

docker build --platform "$CLI_MANYLINUX_PLATFORM" \
  --tag "$CLI_MANYLINUX_IMAGE" \
  --build-arg "RUST_VERSION=$CLI_RUST_VERSION" \
  --build-arg "CLI_GCC_TOOLSET=$CLI_GCC_TOOLSET" \
  --build-arg "CLI_GCC_VERSION=$CLI_GCC_VERSION" \
  --build-arg "CLI_GCC_RPM=$CLI_GCC_RPM" \
  --build-arg "CLI_GXX_RPM=$CLI_GXX_RPM" \
  --build-arg "RUSTUP_INIT_URL=$CLI_RUSTUP_INIT_URL" \
  --build-arg "RUSTUP_INIT_SHA256=$CLI_RUSTUP_INIT_SHA256" \
  --file "$REPO_ROOT/$CLI_MANYLINUX_DOCKERFILE" \
  "$REPO_ROOT/scripts/release"
validate_image

printf 'provision-cli-manylinux-x86_64: pass; image=%s\n' "$CLI_MANYLINUX_IMAGE"
