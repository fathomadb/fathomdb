# Contributing to FathomDB

Thank you for your interest in contributing to FathomDB.

## Getting started

- Read the public [Contributing Guide](docs/contributing/index.md) for the
  repository source map, toolchain versions, environment provisioning, and
  verification commands.
- Read [AGENTS.md](AGENTS.md) for contributor and AI coding agent invariants,
  TDD requirements, comment policy, and interface contract rules.
- Review our [Code of Conduct](CODE_OF_CONDUCT.md) and
  [Security Policy](SECURITY.md) before participating.

## Development workflow

1. Provision a checkout-owned environment from the repository root:
   - Rust stable per `rust-toolchain.toml`
   - Root and TypeScript Node tooling (`npm ci` and `cd src/ts && npm ci`)
   - Checkout-owned Python environment
     (`bash scripts/setup-python-owned.sh --provision`)
2. Follow TDD: write a failing test first, verify it fails for the expected
   reason, then implement the fix without weakening the test. Use real
   databases for integration tests rather than mocking the database.
3. Update matching documentation and interface contracts in the same PR
   whenever public APIs, CLI flags, MCP tools, or schema behavior change.
4. Run proportional verification before opening a PR:
   - Markdown / docs changes: `./scripts/agent-lint-md.sh` (and
     `./scripts/agent-lint-docs.sh` for changes under `docs/`).
   - Code, test, or script changes: `./scripts/agent-verify.sh`.

## Pull requests

Keep pull requests focused, include a concise summary and verification output,
and never commit secrets or bypass repository git hooks.
