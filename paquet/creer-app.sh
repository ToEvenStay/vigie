#!/bin/sh
# Compile Vigie et fabrique dist/Vigie.app
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"

cargo build --release
if [ ! -f paquet/Vigie.icns ]; then
    tmp=$(mktemp -d)
    swift paquet/icone.swift "$tmp/Vigie.iconset"
    iconutil -c icns "$tmp/Vigie.iconset" -o paquet/Vigie.icns
    rm -r "$tmp"
fi

app=dist/Vigie.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/vigie "$app/Contents/MacOS/vigie"
cp paquet/Info.plist "$app/Contents/Info.plist"
cp paquet/Vigie.icns "$app/Contents/Resources/Vigie.icns"
codesign --force --sign - "$app"
echo "Prêt : $PWD/$app"
