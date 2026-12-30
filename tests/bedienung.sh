#!/bin/bash
# Bedienungstest in einer abgeschotteten, unsichtbaren Sitzung: eigenes HOME, eigener Bus, eigener Bildschirm.
# Aufruf: tests/bedienung.sh [ORDNER FÜR BILDSCHIRMFOTOS]; vorher `cargo build --examples`.
# TEMNORA_ABLAUF=felder, =einstellungen oder =kugeln prüft nur diesen Teil.
set -e
cd "$(dirname "$0")/.."
E=$PWD/${CARGO_TARGET_DIR:-target}/debug/examples; case $CARGO_TARGET_DIR in /*) E=$CARGO_TARGET_DIR/debug/examples;; esac
A=$(mktemp -d); trap 'rm -rf "$A"' EXIT
mkdir -m 700 "$A/bilder"
"$E/testdaten" "$A/bilder"
for ablauf in ${TEMNORA_ABLAUF:-alles felder einstellungen kugeln}; do
  # Jeder Ablauf mit frischem HOME und eigener Sitzung
  L="$A/$ablauf"; mkdir -m 700 "$L" "$L/run" "$L/home"
  env -i PATH="$PATH" LANG="${LANG:-C.UTF-8}" HOME="$L/home" XDG_RUNTIME_DIR="$L/run" GSETTINGS_BACKEND=memory GTK_A11Y=none TEMNORA_ISOLIERT=ja TEMNORA_ABLAUF="$ablauf" \
    timeout 240 dbus-run-session -- mutter --headless --wayland --no-x11 --wayland-display temnora-test --virtual-monitor 1400x900 -- \
    env WAYLAND_DISPLAY=temnora-test GDK_BACKEND=wayland "$E/bedienung" "$A/bilder" ${1:+"$(realpath "$1")"} 2>"$L/fehler" | tee "$L/aus"
  grep -iE 'panicked|critical' -A3 "$L/fehler" || true
  grep -q ' 0 schlecht$' "$L/aus"
done
