#!/usr/bin/env bash
# Run from the repository root. Cargo should only see the consumer's profile.
set -euo pipefail
workspace=$(mktemp -d)
trap 'rm -rf "$workspace"' EXIT
mkdir "$workspace/rust"
cp -r Cargo.toml src benches "$workspace/rust/"
cp Cargo.lock rust-toolchain.toml "$workspace/"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cd "$workspace"
printf '[workspace]\nmembers = ["rust"]\nresolver = "3"\n' > Cargo.toml
cargo check --locked -p platform-mem 2>&1 | tee check.log
if grep -Ei 'warning:.*(profiles for the non root|homepage)' check.log; then
    exit 1
fi
