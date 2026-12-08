#!/usr/bin/env bash
set -euo pipefail
CARGO=/usr/local/cargo/bin/cargo
cd /src

echo "== fmt =="
$CARGO fmt --all -- --check

echo "== clippy núcleo/CLI =="
$CARGO clippy -p micstream-core -p micstream-cli --all-targets -- -D warnings

echo "== tests núcleo =="
$CARGO test -p micstream-core -- --test-threads=2

echo "== clippy GUI (Windows) =="
$CARGO clippy --target x86_64-pc-windows-gnu -p micstream-app --all-targets -- -D warnings

echo "== build Windows =="
$CARGO build --release --target x86_64-pc-windows-gnu -p micstream-app -p micstream-cli
mkdir -p dist
cp /build/target/x86_64-pc-windows-gnu/release/MicStream.exe dist/
cp /build/target/x86_64-pc-windows-gnu/release/micstream-cli.exe dist/

echo "OK: dist/MicStream.exe"
