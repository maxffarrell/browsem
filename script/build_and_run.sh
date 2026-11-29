#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
mode="${1:-run}"
case "$mode" in
    run|--build|--verify|--logs|--debug) ;;
    *) echo "usage: $0 [--build | --verify | --logs | --debug]" >&2; exit 2 ;;
esac

cargo build --locked
bundle="$PWD/dist/Browsem.app"
binary="$bundle/Contents/MacOS/Browsem"
mkdir -p "$bundle/Contents/MacOS"
cp target/debug/browsem "$binary"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>Browsem</string>
    <key>CFBundleIdentifier</key><string>dev.browsem.browser</string>
    <key>CFBundleName</key><string>Browsem</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>NSPrincipalClass</key><string>NSApplication</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
/usr/bin/codesign --force --sign - "$bundle"
if [[ "$mode" == --build ]]; then
    exit 0
fi

open_args=(-a "$bundle")
if [[ -n "${BROWSEM_CONFIG_FILE:-}" ]]; then
    open_args+=(--env "BROWSEM_CONFIG_FILE=$BROWSEM_CONFIG_FILE")
elif [[ -f "$PWD/.env" ]]; then
    open_args+=(--env "BROWSEM_CONFIG_FILE=$PWD/.env")
fi
if [[ -n "${BROWSEM_DATA_DIR:-}" ]]; then
    open_args+=(--env "BROWSEM_DATA_DIR=$BROWSEM_DATA_DIR")
fi
if [[ -n "${BROWSEM_WEBDRIVER:-}" ]]; then
    open_args+=(--env "BROWSEM_WEBDRIVER=$BROWSEM_WEBDRIVER")
fi
if [[ "$mode" == --logs ]]; then
    mkdir -p target
    log="$PWD/target/browsem.log"
    touch "$log"
    open_args+=(--stdout "$log" --stderr "$log")
fi
/usr/bin/open "${open_args[@]}"
case "$mode" in
    --verify) sleep 1; /usr/bin/pgrep -x Browsem ;;
    --logs) tail -f "$log" ;;
    --debug) lldb -n Browsem ;;
esac
