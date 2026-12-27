#!/usr/bin/env bash
# All rust-script jobs use the Linux x64 runner. Verify the official release
# artifact instead of relying on cargo-binstall's inferred download source.
set -euo pipefail
version=0.36.0
digest=974484518ebd6dbe18f356fd5446171c43dc590d7189c53e7482b36c3af88a4b
bin="$RUNNER_TEMP/rust-script-bin"
mkdir -p "$bin"
curl -fsSL --retry 3 "https://github.com/fornwall/rust-script/releases/download/$version/rust-script-x86_64-unknown-linux-gnu.tar.gz" -o "$bin/archive"
echo "$digest  $bin/archive" | sha256sum -c -
tar -xzf "$bin/archive" -C "$bin" rust-script
test "$("$bin/rust-script" --version)" = "rust-script $version"
echo "$bin" >> "$GITHUB_PATH"
