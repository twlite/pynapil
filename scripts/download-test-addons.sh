#!/usr/bin/env bash
set -euo pipefail

destination="${1:?destination directory required}"
mkdir -p "$destination"
destination="$(cd "$destination" && pwd)"

fetch() {
    local name="$1" package="$2"
    mkdir -p "$destination/$name"
    (
        cd "$destination/$name"
        archive="$(npm pack "$package" --silent)"
        tar -xzf "$archive"
    )
}

case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*)
        fetch canvas '@napi-rs/canvas-win32-x64-msvc@1.2.1'
        fetch xxhash '@node-rs/xxhash-win32-x64-msvc@1.7.8'
        fetch bcrypt '@node-rs/bcrypt-win32-x64-msvc@2.0.0'
        fetch swc '@swc/core-win32-x64-msvc@1.16.32'
        fetch watcher '@parcel/watcher-win32-x64@2.6.0'
        fetch vectorizer '@neplex/vectorizer-win32-x64-msvc@0.1.0'
        ;;
    Linux)
        fetch canvas '@napi-rs/canvas-linux-x64-gnu@1.2.1'
        fetch xxhash '@node-rs/xxhash-linux-x64-gnu@1.7.8'
        fetch bcrypt '@node-rs/bcrypt-linux-x64-gnu@2.0.0'
        fetch swc '@swc/core-linux-x64-gnu@1.16.32'
        fetch serialport '@serialport/bindings-cpp@13.0.1'
        fetch watcher '@parcel/watcher-linux-x64-glibc@2.6.0'
        fetch sharp '@img/sharp-linux-x64@0.35.6'
        fetch vectorizer '@neplex/vectorizer-linux-x64-gnu@0.1.0'
        fetch vips '@img/sharp-libvips-linux-x64@1.3.5'
        ;;
    *)
        echo "No pinned package fixtures for this platform" >&2
        exit 1
        ;;
esac
