#!/usr/bin/env bash
# Local CI: formatting, lints (warnings are errors), tests.
set -euo pipefail
cd "$(dirname "$0")"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
