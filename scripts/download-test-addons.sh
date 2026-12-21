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

fetch canvas '@napi-rs/canvas-linux-x64-gnu@1.2.1'
fetch xxhash '@node-rs/xxhash-linux-x64-gnu@1.7.8'
fetch bcrypt '@node-rs/bcrypt-linux-x64-gnu@2.0.0'
