#!/bin/bash
# Collects temnora.exe with every library it needs into dist/temnora, so it starts without MSYS2. Run inside MSYS2 UCRT64.
set -euo pipefail
z=dist/temnora
rm -rf dist
mkdir -p "$z/bin" "$z/share/glib-2.0/schemas" "$z/lib"
cp target/release/temnora.exe "$z/bin/"
# Image loaders are opened at run time and do not show up in the program itself
cp -r "$MINGW_PREFIX/lib/gdk-pixbuf-2.0" "$z/lib/"
find "$z/bin" "$z/lib" -name '*.exe' -o -name '*.dll' | while read -r f; do ldd "$f"; done |
    awk -v p="$MINGW_PREFIX/bin/" 'index($3, p) == 1 { print $3 }' | sort -u | while read -r f; do cp "$f" "$z/bin/"; done
cp "$MINGW_PREFIX"/share/glib-2.0/schemas/org.gtk.gtk4.* "$z/share/glib-2.0/schemas/"
glib-compile-schemas "$z/share/glib-2.0/schemas"
mkdir -p "$z/share/icons"
cp -r "$MINGW_PREFIX/share/icons/hicolor" "$MINGW_PREFIX/share/icons/Adwaita" "$z/share/icons/"
# Licences of the libraries travel with them
cp -r "$MINGW_PREFIX/share/licenses" "$z/share/"
cp LICENSE README.md "$z/"
missing=$(ldd "$z/bin/temnora.exe" | grep -i 'not found' || true)
[ -z "$missing" ] || { echo "$missing"; exit 1; }
du -sh "$z"
