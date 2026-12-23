#!/bin/sh
# Installs Vigie, a small macOS app that shows your local dev servers.
#   curl -fsSL https://vigie.toevenstay.com/install.sh | sh
#
# What it does: downloads the latest release from GitHub, checks its SHA-256,
# copies Vigie.app to /Applications (or ~/Applications) and opens it. No sudo.
# To uninstall, quit Vigie and move the app to the Trash.
set -eu

fail() {
    echo "Vigie: $1" >&2
    exit 1
}

main() {
    base="${VIGIE_URL:-https://github.com/ToEvenStay/vigie/releases/latest/download}"

    [ "$(uname -s)" = Darwin ] || fail "this installer is for macOS."
    [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ] ||
        fail "an Apple Silicon Mac (M1 or later) is required."
    version=$(sw_vers -productVersion)
    major=${version%%.*}
    rest=${version#*.}
    minor=${rest%%.*}
    if [ "$major" -lt 14 ] || { [ "$major" -eq 14 ] && [ "$minor" -lt 4 ]; }; then
        fail "macOS 14.4 or later is required (this Mac runs $version)."
    fi

    tmp=$(mktemp -d)
    trap 'hdiutil detach -quiet "$tmp/image" 2>/dev/null || true; rm -rf "$tmp"' EXIT

    echo "Downloading Vigie..."
    curl -fsSL "$base/Vigie.dmg" -o "$tmp/Vigie.dmg" || fail "download failed."
    curl -fsSL "$base/Vigie.dmg.sha256" -o "$tmp/Vigie.dmg.sha256" || fail "download failed."
    (cd "$tmp" && shasum -a 256 -c Vigie.dmg.sha256 >/dev/null 2>&1) ||
        fail "the downloaded file is damaged (checksum mismatch). Please try again."

    mkdir "$tmp/image"
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/image" "$tmp/Vigie.dmg" ||
        fail "could not open the disk image."

    dir="${VIGIE_DIR:-/Applications}"
    if [ ! -w "$dir" ]; then
        dir="$HOME/Applications"
        mkdir -p "$dir"
    fi

    # Copy next to the old version first, so a failed copy never leaves you without the app.
    rm -rf "$dir/.Vigie.new"
    ditto "$tmp/image/Vigie.app" "$dir/.Vigie.new" || fail "could not copy to $dir."
    pkill -f "^$dir/Vigie.app/Contents/MacOS/vigie" 2>/dev/null || true
    rm -rf "$dir/Vigie.app"
    mv "$dir/.Vigie.new" "$dir/Vigie.app"

    echo "Installed in $dir/Vigie.app"
    [ -n "${VIGIE_NO_OPEN:-}" ] || open "$dir/Vigie.app"
}

# Everything runs from here, so a download cut halfway executes nothing.
main
