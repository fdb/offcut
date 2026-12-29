#!/bin/sh
# Builds target/Offcut.app for Apple silicon and Intel, and a zip of it.
# With --install the app also goes to ~/Applications.
set -eu
cd "$(dirname "$0")/.."

install=
case "${1:-}" in
  "") ;;
  --install) install=1 ;;
  *) echo "usage: scripts/release_mac.sh [--install]" >&2; exit 2 ;;
esac

version=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml)
app=target/Offcut.app
zip=target/Offcut-$version-mac.zip

# The same version as LSMinimumSystemVersion below.
export MACOSX_DEPLOYMENT_TARGET=13.0
# Keeps the folders of this computer out of the program. 1f separates the flags.
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s' \
  "--remap-path-prefix=$HOME=/home" "--remap-path-prefix=$PWD=/offcut")
export CARGO_ENCODED_RUSTFLAGS
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --locked -p offcut \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

rm -rf "$app" "$zip"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/offcut" \
  target/aarch64-apple-darwin/release/offcut target/x86_64-apple-darwin/release/offcut
strip -x "$app/Contents/MacOS/offcut"
cp app/Offcut.icns "$app/Contents/Resources/Offcut.icns"
cp LICENSE "$app/Contents/Resources/LICENSE"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Offcut</string>
<key>CFBundleIdentifier</key><string>local.offcut</string>
<key>CFBundleExecutable</key><string>offcut</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleIconFile</key><string>Offcut</string>
<key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>CFBundleDocumentTypes</key><array>
<dict>
<key>CFBundleTypeName</key><string>SVG drawing</string>
<key>CFBundleTypeRole</key><string>Viewer</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>public.svg-image</string></array>
</dict>
<dict>
<key>CFBundleTypeName</key><string>G-code</string>
<key>CFBundleTypeRole</key><string>Editor</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>local.offcut.gcode</string></array>
</dict>
</array>
<key>UTImportedTypeDeclarations</key><array>
<dict>
<key>UTTypeIdentifier</key><string>local.offcut.gcode</string>
<key>UTTypeDescription</key><string>G-code</string>
<key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
<key>UTTypeTagSpecification</key><dict>
<key>public.filename-extension</key><array>
<string>gcode</string><string>nc</string><string>ngc</string><string>tap</string>
</array>
</dict>
</dict>
</array>
</dict></plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "$zip"
if [ -n "$install" ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/Offcut.app"
  ditto "$app" "$HOME/Applications/Offcut.app"
  echo "$HOME/Applications/Offcut.app"
fi
echo "$app"
echo "$zip"
