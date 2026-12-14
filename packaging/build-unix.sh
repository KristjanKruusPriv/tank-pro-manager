#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release --manifest-path desktop/Cargo.toml
gui="$(cargo metadata --locked --format-version 1 --no-deps --manifest-path desktop/Cargo.toml | python -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/pedal-workbench"
bundle=(python -m PyInstaller --noconfirm --clean --onefile --specpath build
    --add-data "$PWD/tankpro/effects.json:tankpro" --add-data "$PWD/tankpro/web:tankpro/web"
    --hidden-import rtmidi._rtmidi)
mkdir -p build dist
if [[ $(uname) == Darwin ]]; then
    "${bundle[@]}" --name tankpro-backend packaging/launcher.py
    app=dist/TankProTool.app
    mkdir -p "$app/Contents/MacOS"
    cp "$gui" "$app/Contents/MacOS/TankProTool"
    cp dist/tankpro-backend "$app/Contents/MacOS/"
    python - <<'PY'
import plistlib
with open("dist/TankProTool.app/Contents/Info.plist", "wb") as stream:
    plistlib.dump(dict(CFBundleName="TankProTool", CFBundleExecutable="TankProTool",
                       CFBundleIdentifier="com.kristjankruuspriv.tankprotool", CFBundlePackageType="APPL",
                       CFBundleVersion="1", CFBundleShortVersionString="0.1.0",
                       NSMicrophoneUsageDescription="Record the pedal USB audio return for level matching."), stream)
PY
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
    python packaging/smoke.py "$app/Contents/MacOS/tankpro-backend"
    ditto -c -k --keepParent "$app" "dist/TankProTool-macOS-$(uname -m).zip"
else
    "${bundle[@]}" --name TankProTool --add-binary "$gui:." packaging/launcher.py
    python packaging/smoke.py dist/TankProTool
    tar -C dist -czf "dist/TankProTool-Ubuntu-$(uname -m).tar.gz" TankProTool
fi
