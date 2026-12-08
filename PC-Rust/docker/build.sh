#!/usr/bin/env bash
set -euo pipefail
CARGO=/usr/local/cargo/bin/cargo
cd /src

$CARGO build --release --target x86_64-pc-windows-gnu -p micstream-app -p micstream-cli

mkdir -p dist
cp /build/target/x86_64-pc-windows-gnu/release/MicStream.exe dist/
cp /build/target/x86_64-pc-windows-gnu/release/micstream-cli.exe dist/

echo "Listo: dist/MicStream.exe y dist/micstream-cli.exe"
