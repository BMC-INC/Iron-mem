# Contributing to IronMem

IronMem provides persistent project memory for coding assistants. Keep the default SQLite installation local and lightweight.

## Before you open a PR

Open an issue first. Describe what you want to change and why. This saves both of us time — if the change doesn't fit the project's direction, better to know before you build it.

## Scope

Bug fixes, regression tests, performance improvements and documentation are welcome for the CLI, MCP server, REST API, workbench, hooks and supported optional integrations. The [reference](docs/reference.md) describes supported storage backends and configuration. Discuss new runtime dependencies, storage backends and remote services in an issue before adding them. Keep optional dependencies off the default runtime path.

## Tests

Add automated tests for every major new capability. Include a regression test when fixing a bug where practical. Exercise the affected interface and its failure cases. Describe the commands and results in the pull request. For documentation-only changes, check the links and examples you changed.

## How to submit a PR

1. Fork the repo
2. Create a branch: `git checkout -b fix/your-fix-name`
3. Make your changes
4. For Rust changes, run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Verify hooks end to end when changing them
5. Open a PR against `main` with a clear description of what changed and why

## Code style

Standard Rust formatting. Run `cargo fmt` before submitting. No warnings allowed — `cargo clippy` should pass clean.

## Questions

Use [Issues](https://github.com/BMC-INC/Iron-mem/issues) for general questions. For a suspected vulnerability, follow the [security policy](SECURITY.md).

## Project decisions and delivery

See [governance and responsibilities](GOVERNANCE.md) and the
[roadmap through December 2027](docs/roadmap.md). Update the reference,
examples and installation instructions when behavior changes. Track and fix
stale instructions as defects. Use supported APIs and replace deprecated
ones when compatible alternatives exist. Run the [assurance checks](docs/assurance.md)
when changing native code or dependency versions.

## Local developer setup

On a POSIX development machine install stable Rust with rustfmt and Clippy,
a C/C++ compiler, CMake, Python 3.12 or newer with venv, Node 22 or newer,
npm and Make. From a clean checkout run `make dev`. This creates a Python
environment in target/dev-tools, installs the Python client and test tools,
installs locked gateway and TypeScript packages, builds the SDK and prepares
the default Rust executable and tests. Activate it with
`source target/dev-tools/bin/activate`. Run `make check`, then
`npm test --prefix sdk/typescript` and `npm test --prefix deploy/cloudflare-gateway`.
The default tests use local fixtures and need no cloud provider or model key.
Use a disposable PostgreSQL 16 database for the optional integration tests.
The [assurance instructions](docs/assurance.md) cover the separate nightly
analysis toolchain. Production credentials are unnecessary.
