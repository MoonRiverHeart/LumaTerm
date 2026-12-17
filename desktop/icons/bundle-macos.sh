#!/bin/bash
# From the repository root after cargo build --release on macOS.
set -eu
app=target/release/LumaTerm.app
contents=$app/Contents
version=$(awk -F '"' '/^version =/{print $2; exit}' Cargo.toml)
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m 755 target/release/lumaterm "$contents/MacOS/lumaterm"
cp desktop/icons/LumaTerm.icns desktop/fonts/NOTICE.txt LICENSE "$contents/Resources/"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>dev.moonriverheart.LumaTerm</string>
    <key>CFBundleExecutable</key><string>lumaterm</string>
    <key>CFBundleIconFile</key><string>LumaTerm.icns</string>
    <key>CFBundleName</key><string>LumaTerm</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify "$app"
ditto -c -k --keepParent "$app" target/release/LumaTerm.app.zip
