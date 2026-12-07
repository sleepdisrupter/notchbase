#!/bin/sh
# Run on a linked macOS debug binary. This never executes the application.
set -eu
binary=${1:-target/debug/notchbase}
imports=$(nm -um "$binary")
pointers=$(otool -Iv "$binary")
if printf '%s\n%s\n' "$imports" "$pointers" | grep -E 'OBJC_CLASS_\$_SCRecordingOutput(Configuration)?([[:space:]]|$)'; then
    printf '%s\n' 'Found a static import of a macOS 15 recording class.' >&2
    exit 1
fi
printf '%s\n' 'SCRecordingOutput and SCRecordingOutputConfiguration have no static imports.'
