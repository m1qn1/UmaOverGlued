#!/usr/bin/env bash
# Builds UmaOverGlued-x86_64.AppImage from a release build.
#
#   packaging/appimage.sh [OUT_DIR]     # default: target/appimage
#
# Nothing is bundled but the binary: it needs the host's PipeWire (to read gamescope's
# stream; bundling libpipewire would mismatch the host's daemon and plugins) and OpenGL,
# Wayland/X11 libraries, which any desktop has. The AppImage runs on distros with the build
# machine's glibc or newer: CI builds on Ubuntu 24.04 (glibc 2.39; 22.04's PipeWire 0.3.48
# is too old for the pipewire crate).
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/appimage}
cargo build --release --locked -p uma_over_glued

app="$out/AppDir"
rm -rf "$app"
mkdir -p "$app/usr/bin" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps"
install -m755 "${CARGO_TARGET_DIR:-target}/release/uma_over_glued" "$app/usr/bin/"
install -m644 packaging/umaoverglued.desktop "$app/umaoverglued.desktop"
install -m644 packaging/umaoverglued.desktop "$app/usr/share/applications/"
install -m644 packaging/icon.png "$app/umaoverglued.png"
install -m644 packaging/icon.png "$app/usr/share/icons/hicolor/256x256/apps/umaoverglued.png"
cat > "$app/AppRun" <<'APPRUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/uma_over_glued" "$@"
APPRUN
chmod 755 "$app/AppRun"

tool="$out/appimagetool-x86_64.AppImage"
if [ ! -x "$tool" ]; then
    curl -fsSL -o "$tool" \
        https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod 755 "$tool"
fi
# Extract-and-run: works without FUSE (CI runners, containers).
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$tool" --no-appstream "$app" "$out/UmaOverGlued-x86_64.AppImage"
echo "built $out/UmaOverGlued-x86_64.AppImage"
