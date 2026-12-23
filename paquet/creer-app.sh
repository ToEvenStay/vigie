#!/bin/sh
# Compile Vigie, puis fabrique dist/Vigie.app et l'installateur dist/Vigie.dmg
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"

# Sans cela, les messages d'erreur de Rust garderaient les chemins de ce Mac.
# (Séparateur 0x1f : accepte les dossiers dont le nom contient des espaces.)
sep=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/cargo${sep}--remap-path-prefix=$PWD=/vigie" \
    cargo build --release --locked
if [ ! -f paquet/Vigie.icns ]; then
    tmp=$(mktemp -d)
    swift paquet/icone.swift "$tmp/Vigie.iconset"
    iconutil -c icns "$tmp/Vigie.iconset" -o paquet/Vigie.icns
    rm -r "$tmp"
fi

app=dist/Vigie.app
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/vigie "$app/Contents/MacOS/vigie"
cp paquet/Info.plist "$app/Contents/Info.plist"
cp paquet/Vigie.icns LICENSE "$app/Contents/Resources/"
codesign --force --sign - "$app"

# Image disque classique : on glisse Vigie sur le raccourci Applications.
image=$(mktemp -d)
cp -R "$app" "$image/"
ln -s /Applications "$image/Applications"
hdiutil create -quiet -volname Vigie -srcfolder "$image" -fs HFS+ -format UDZO dist/Vigie.dmg
rm -r "$image"
(cd dist && shasum -a 256 Vigie.dmg > Vigie.dmg.sha256)
echo "Prêt : dist/Vigie.app et dist/Vigie.dmg"
