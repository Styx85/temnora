#!/bin/bash
# Bedienungstest in einer abgeschotteten, unsichtbaren Sitzung: eigenes HOME, eigener Bus, eigener Bildschirm.
# Aufruf: tests/bedienung.sh [ORDNER FÜR BILDSCHIRMFOTOS]; vorher `cargo build --examples`.
set -e
cd "$(dirname "$0")/.."
E=$PWD/${CARGO_TARGET_DIR:-target}/debug/examples; case $CARGO_TARGET_DIR in /*) E=$CARGO_TARGET_DIR/debug/examples;; esac
A=$(mktemp -d); trap 'rm -rf "$A"' EXIT
mkdir -m 700 "$A/run" "$A/home" "$A/bilder"
"$E/testdaten" "$A/bilder"
env -i PATH="$PATH" LANG="${LANG:-C.UTF-8}" HOME="$A/home" XDG_RUNTIME_DIR="$A/run" GSETTINGS_BACKEND=memory GTK_A11Y=none TOMELA_ISOLIERT=ja \
  timeout 110 dbus-run-session -- mutter --headless --wayland --no-x11 --wayland-display tomela-test --virtual-monitor 1400x900 -- \
  env WAYLAND_DISPLAY=tomela-test GDK_BACKEND=wayland "$E/bedienung" "$A/bilder" ${1:+"$(realpath "$1")"} 2>"$A/fehler" | tee "$A/aus"
grep -iE 'panicked|critical' -A3 "$A/fehler" || true
grep -q ' 0 schlecht$' "$A/aus"
