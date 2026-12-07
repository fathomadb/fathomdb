# Security Policy

## Supported versions

FathomDB is pre-1.0 beta. Security fixes are applied to `main` and released on
the latest published `0.8.x` minor/micro version. Earlier pre-1.0 versions do
not receive backports.

## Reporting a vulnerability

Please do **not** report security vulnerabilities through public GitHub issues
or pull requests.

Instead, report vulnerabilities privately through
[GitHub Security Advisories](https://github.com/fathomadb/fathomdb/security/advisories/new).

Please include:

- Affected version(s), platform/architecture, and binding (Rust, Python,
  TypeScript, CLI, or MCP server).
- A minimal reproduction or proof of concept.
- Assessment of impact (for example, scope isolation bypass, arbitrary file
  access, corruption, or denial of service).

## Disclosure process

Maintainers will acknowledge private reports within 5 business days, coordinate
a fix and verification test, and publish a coordinated advisory once patched
artifacts are available.
