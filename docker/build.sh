#!/bin/sh
# Runs inside the savedeck-rust container. /work = project, /work/target = docker volume.
set -eu
MODE="${1:-all}"
cd /work

if [ "$MODE" = "test" ] || [ "$MODE" = "all" ]; then
    cargo test --locked 2>/dev/null || cargo test
fi

if [ "$MODE" = "check" ]; then
    cargo check --all-targets
    cargo check --target x86_64-pc-windows-gnu
fi

if [ "$MODE" = "build" ] || [ "$MODE" = "all" ]; then
    cargo build --release
    cargo build --release --target x86_64-pc-windows-gnu
    mkdir -p dist
    cp target/x86_64-pc-windows-gnu/release/savedeck.exe dist/SaveDeck.exe
    cp target/release/savedeck dist/savedeck-linux-x86_64

    APPDIR=/tmp/AppDir
    rm -rf "$APPDIR"
    mkdir -p "$APPDIR/usr/bin"
    cp target/release/savedeck "$APPDIR/usr/bin/savedeck"
    cp assets/icon.png "$APPDIR/savedeck.png"
    cp linux/SaveDeck.desktop "$APPDIR/SaveDeck.desktop"
    printf '#!/bin/sh\nHERE="$(dirname "$(readlink -f "$0")")"\nexec "$HERE/usr/bin/savedeck" "$@"\n' > "$APPDIR/AppRun"
    chmod +x "$APPDIR/AppRun"
    rm -f dist/SaveDeck-x86_64.AppImage
    ARCH=x86_64 appimagetool --no-appstream "$APPDIR" dist/SaveDeck-x86_64.AppImage
    chmod +x dist/SaveDeck-x86_64.AppImage dist/savedeck-linux-x86_64
    ls -la dist
fi
