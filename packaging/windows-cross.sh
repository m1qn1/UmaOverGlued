#!/usr/bin/env bash
# Builds the Windows executables on Linux without installing anything on the host: a
# rootless podman (or docker) container with Rust and MinGW-w64.
#
#   packaging/windows-cross.sh [cargo args...]     # default: build --release -p uma_over_glued
#
# Output: target/cross/x86_64-pc-windows-gnu/{release,debug}/. Release builds for users come from
# CI (MSVC); this is for trying the Windows build under Wine.
set -euo pipefail
cd "$(dirname "$0")/.."
engine=$(command -v podman || command -v docker)
image=localhost/uog-windows-cross:latest
if ! "$engine" image exists "$image" 2>/dev/null; then
    "$engine" build -t "$image" -f - "$(mktemp -d)" <<'DOCKERFILE'
FROM docker.io/library/rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu
ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
DOCKERFILE
fi
args=("$@")
[ ${#args[@]} -eq 0 ] && args=(build --release -p uma_over_glued)
mkdir -p target/cross-cargo-home
exec "$engine" run --rm \
    -v "$PWD":/src:z -w /src \
    -v "$PWD/target/cross-cargo-home":/usr/local/cargo/registry:z \
    -e CARGO_TARGET_DIR=/src/target/cross \
    "$image" cargo "${args[0]}" --target x86_64-pc-windows-gnu "${args[@]:1}"
