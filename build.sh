#!/bin/sh
# Builds target/x86_64-pc-windows-gnu/release/sshfs-win-tray.exe inside Docker.
# Usage: ./build.sh            release build + unit tests
#        ./build.sh cargo ...  run any cargo command in the build container
set -e
IMAGE=sshfs-win-tray-build
cd "$(dirname "$0")"

if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
    docker build -t "$IMAGE" .
fi

run() {
    docker run --rm -u "$(id -u):$(id -g)" \
        -e CARGO_HOME=/work/target/cargo-home \
        -v "$PWD":/work -w /work "$IMAGE" "$@"
}

if [ $# -gt 0 ]; then
    run "$@"
else
    run cargo test
    run cargo build --release --target x86_64-pc-windows-gnu
    ls -l target/x86_64-pc-windows-gnu/release/sshfs-win-tray.exe
fi
