#!/usr/bin/env bash
# Runs a Windows executable under Wine on a virtual X screen (Xvfb), in a container, so
# nothing shows on your desktop. For smoke tests of the Windows build without Windows.
#
#   packaging/wine-run.sh [--shot FILE.png] EXE [ARGS...]
#
# Paths must be inside the repository (it's mounted at /src). --shot saves a screenshot of
# the virtual screen just before the program exits (or after --shot-after seconds). The
# program is stopped after UOG_WINE_LIMIT seconds (default 600).
set -euo pipefail
cd "$(dirname "$0")/.."
engine=$(command -v podman || command -v docker)
image=localhost/uog-wine:4
if ! "$engine" image exists "$image" 2>/dev/null; then
    "$engine" build -t "$image" -f - "$(mktemp -d)" <<'DOCKERFILE'
FROM docker.io/library/debian:trixie-slim
# Wine 10 (Rust's std needs bcryptprimitives.dll, which Wine 8 lacks).
RUN apt-get update \
    && apt-get install -y --no-install-recommends wine wine64 xvfb xauth x11-apps \
       imagemagick procps ca-certificates fonts-dejavu-core \
       libgl1 libgl1-mesa-dri libegl1 mesa-vulkan-drivers libvulkan1 \
    && rm -rf /var/lib/apt/lists/*
ENV WINEDEBUG=-all WINEPREFIX=/root/.wine
# Create the prefix now (it needs a display), without Mono / Gecko install dialogs.
RUN (Xvfb :9 >/dev/null 2>&1 &) && sleep 1 \
    && DISPLAY=:9 WINEDLLOVERRIDES=mscoree,mshtml= timeout 900 wine wineboot --init \
    && timeout 600 wineserver -w && test -f /root/.wine/system.reg
DOCKERFILE
fi
shot=""
shot_after=""
while [ $# -gt 0 ]; do
    case "$1" in
        --shot) shot=$2; shift 2 ;;
        --shot-after) shot_after=$2; shift 2 ;;
        *) break ;;
    esac
done
exe=$1; shift
inner='
set -e
mkdir -p /tmp/xdg && chmod 700 /tmp/xdg && export XDG_RUNTIME_DIR=/tmp/xdg
Xvfb :9 -screen 0 1920x1080x24 >/dev/null 2>&1 &
export DISPLAY=:9
sleep 1
if [ -n "$SHOT" ] && [ -n "$SHOT_AFTER" ]; then
    wine "$EXE" "$@" & pid=$!
    sleep "$SHOT_AFTER"
    xwd -root -silent | convert xwd:- "$SHOT"
    kill $pid 2>/dev/null || true
    wineserver -k || true
    exit 0
fi
status=0
timeout "$LIMIT" wine "$EXE" "$@" || status=$?
[ $status -eq 124 ] && echo "wine-run: stopped after $LIMIT s" >&2
[ -n "$SHOT" ] && xwd -root -silent | convert xwd:- "$SHOT"
exit $status
'
exec "$engine" run --rm -v "$PWD":/src:z -w /src \
    -e EXE="$exe" -e SHOT="$shot" -e SHOT_AFTER="$shot_after" -e LIMIT="${UOG_WINE_LIMIT:-600}" \
    "$image" bash -c "$inner" bash "$@"
