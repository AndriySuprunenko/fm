#!/usr/bin/env bash
# Build fm.app and a drag-to-install fm-<version>.dmg.
#
# Usage: scripts/make-dmg.sh [options]
#
#   --native     build only for this Mac's CPU (faster; default is a
#                universal app for Apple silicon and Intel Macs)
#   --install    also copy fm.app to /Applications (replacing an old one)
#   --publish    also upload the DMG to a GitHub pre-release v<version>
#                (needs the gh CLI, logged in)
#
# Output: dist/fm.app and dist/fm-<version>.dmg
#
# Signing: by default the app is signed "ad hoc", which is enough on your own
# Mac. Other people get a one-time "Open Anyway" prompt (see the release
# notes). To sign with an Apple Developer ID and notarize instead, set:
#   SIGN_ID="Developer ID Application: Your Name (TEAMID)"
#   NOTARY_PROFILE=<profile saved with `xcrun notarytool store-credentials`>
set -euo pipefail

cd "$(dirname "$0")/.."

universal=1
install=0
publish=0
for arg in "$@"; do
    case "$arg" in
        --native) universal=0 ;;
        --install) install=1 ;;
        --publish) publish=1 ;;
        -h | --help)
            sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown option: $arg (see --help)" >&2
            exit 1
            ;;
    esac
done

[[ "$(uname)" == Darwin ]] || { echo "This script builds a macOS app; run it on a Mac." >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
bundle_id="com.andriysuprunenko.fm"
dist=dist
app="$dist/fm.app"
dmg="$dist/fm-$version.dmg"
step() { printf '\n==> %s\n' "$*"; }

# ---- 1. build -----------------------------------------------------------
# Prefer rustup's toolchain: another Rust earlier in PATH (e.g. Homebrew's)
# usually has only this Mac's target, so a universal build would fail.
cargo=(cargo)
if command -v rustup >/dev/null; then
    cargo=("$(rustup which cargo)")
    export RUSTC="$(rustup which rustc)"
fi
# Strip with Apple's `strip` below instead of cargo's (which needs a working
# rust-objcopy; it is missing its LLVM library in some rustup installs).
export CARGO_PROFILE_RELEASE_STRIP=false

if ((universal)); then
    targets=(aarch64-apple-darwin x86_64-apple-darwin)
    installed=$(rustup target list --installed 2>/dev/null || true)
    for t in "${targets[@]}"; do
        if ! grep -qx "$t" <<<"$installed"; then
            echo "Missing Rust target $t. Install it with:" >&2
            echo "    rustup target add $t" >&2
            echo "or build for this Mac only with --native." >&2
            exit 1
        fi
    done
    bins=()
    for t in "${targets[@]}"; do
        step "Building fm $version for $t"
        "${cargo[@]}" build --release --target "$t"
        bins+=("target/$t/release/fm")
    done
else
    step "Building fm $version for this Mac ($(uname -m))"
    "${cargo[@]}" build --release
    bins=(target/release/fm)
fi

# ---- 2. app bundle ------------------------------------------------------
step "Assembling $app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if ((${#bins[@]} > 1)); then
    lipo -create "${bins[@]}" -output "$app/Contents/MacOS/fm"
else
    cp "${bins[0]}" "$app/Contents/MacOS/fm"
fi
strip -x "$app/Contents/MacOS/fm"

# Icon: assets/icon.png (1024×1024, drawn by scripts/make-icon.swift) → .icns
iconset=$(mktemp -d)/fm.iconset
mkdir -p "$iconset"
for s in 16 32 128 256 512; do
    sips -z $s $s assets/icon.png --out "$iconset/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) assets/icon.png --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/fm.icns"
rm -rf "$(dirname "$iconset")"

cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>                 <string>fm</string>
    <key>CFBundleDisplayName</key>          <string>fm</string>
    <key>CFBundleIdentifier</key>           <string>$bundle_id</string>
    <key>CFBundleVersion</key>              <string>$version</string>
    <key>CFBundleShortVersionString</key>   <string>$version</string>
    <key>CFBundleExecutable</key>           <string>fm</string>
    <key>CFBundleIconFile</key>             <string>fm</string>
    <key>CFBundlePackageType</key>          <string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSApplicationCategoryType</key>    <string>public.app-category.productivity</string>
    <key>LSMinimumSystemVersion</key>       <string>11.0</string>
    <key>NSHighResolutionCapable</key>      <true/>
    <key>NSHumanReadableCopyright</key>     <string>MIT License</string>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" >/dev/null

# ---- 3. sign ------------------------------------------------------------
if [[ -n "${SIGN_ID:-}" ]]; then
    step "Signing with $SIGN_ID"
    codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$app"
else
    step "Signing ad hoc (fine for your own Mac)"
    codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"

# ---- 4. disk image ------------------------------------------------------
step "Creating $dmg"
staging=$(mktemp -d)
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname "fm $version" -srcfolder "$staging" -fs HFS+ -format UDZO -ov "$dmg"
rm -rf "$staging"

if [[ -n "${SIGN_ID:-}" ]]; then
    codesign --force --timestamp --sign "$SIGN_ID" "$dmg"
    if [[ -n "${NOTARY_PROFILE:-}" ]]; then
        step "Notarizing (this can take a few minutes)"
        xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait
        xcrun stapler staple "$dmg"
    fi
fi

# ---- 5. optional: install / publish ------------------------------------
if ((install)); then
    step "Installing to /Applications/fm.app"
    pkill -f "/Applications/fm.app/" 2>/dev/null && sleep 0.5 || true
    rm -rf /Applications/fm.app
    cp -R "$app" /Applications/
fi

if ((publish)); then
    tag="v$version"
    step "Publishing $dmg to GitHub release $tag"
    notes=$(mktemp)
    # This version's section of CHANGELOG.md, if there is one.
    changes=$(awk -v v="## $version" '$0 == v {on = 1; next} /^## / {on = 0} on' CHANGELOG.md 2>/dev/null | sed 's/^### /## /')
    cat >"$notes" <<EOF
Test build of fm $version for macOS 11 or newer (Apple silicon and Intel).
$changes

## Install

1. Download **fm-$version.dmg** below and open it.
2. Drag **fm** onto **Applications**.
3. Open fm from Applications or Spotlight.

## "fm can't be opened" / "Apple could not verify fm"

This test build isn't signed with an Apple Developer ID, so macOS blocks the first launch. To allow it once:

- **macOS 15 and newer:** try to open fm, click **Done**, then go to **System Settings → Privacy & Security**, scroll down to the message about fm, and click **Open Anyway**.
- **macOS 14 and older:** right-click fm in Applications, choose **Open**, then click **Open**.

Or in Terminal: \`xattr -dr com.apple.quarantine /Applications/fm.app\`

## Getting started

Press \`?\` in fm to see every key. The [wiki](https://github.com/AndriySuprunenko/fm/wiki) explains everything else.

Found a bug? [Open an issue](https://github.com/AndriySuprunenko/fm/issues).
EOF
    if gh release view "$tag" >/dev/null 2>&1; then
        gh release upload "$tag" "$dmg" --clobber
        gh release edit "$tag" --notes-file "$notes"
    else
        gh release create "$tag" "$dmg" --prerelease --title "fm $version (test build)" --notes-file "$notes"
    fi
    rm -f "$notes"
    echo "Release: $(gh release view "$tag" --json url -q .url)"
fi

step "Done"
echo "App: $app"
echo "DMG: $dmg ($(du -h "$dmg" | cut -f1))"
echo "SHA-256: $(shasum -a 256 "$dmg" | cut -d' ' -f1)"
