# SaveDeck (Rust) build environment: Linux native + Windows cross (mingw)
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
        mingw-w64 file curl ca-certificates pkg-config \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-pc-windows-gnu
RUN curl -fsSL -o /tmp/appimagetool.AppImage \
      https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage \
    && chmod +x /tmp/appimagetool.AppImage \
    && cd /tmp && ./appimagetool.AppImage --appimage-extract >/dev/null \
    && mv /tmp/squashfs-root /opt/appimagetool \
    && ln -s /opt/appimagetool/AppRun /usr/local/bin/appimagetool
WORKDIR /work
