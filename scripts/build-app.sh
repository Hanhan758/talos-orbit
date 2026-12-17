#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-${TMPDIR:-/tmp}/talos-orbit-dist}"
APP_BUNDLE="${OUT_DIR}/TALOS Orbit.app"

echo "==> 1. 构建 Rust 单二进制引擎 (release)"
(cd "${ROOT_DIR}/engine" && cargo build --release --locked)

echo "==> 2. 构建 SwiftUI 壳与 TalosAskpass (release)"
# 发布包不保留指向构建机的 Swift 调试路径。
(cd "${ROOT_DIR}/app" && swift build -c release -debug-info-format none \
    -Xswiftc -file-prefix-map -Xswiftc "$(pwd -P)=Orbit")

echo "==> 3. 组装 macOS .app 包 -> ${APP_BUNDLE}"
rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS"
mkdir -p "${APP_BUNDLE}/Contents/Resources/Tools"

cp "${ROOT_DIR}/app/Info.plist" "${APP_BUNDLE}/Contents/Info.plist"
cp "${ROOT_DIR}/app/.build/release/TalosOrbit" "${APP_BUNDLE}/Contents/MacOS/TalosOrbit"
cp "${ROOT_DIR}/engine/target/release/talos-orbit-engine" "${APP_BUNDLE}/Contents/Resources/Tools/talos-orbit-engine"
cp "${ROOT_DIR}/app/.build/release/TalosAskpass" "${APP_BUNDLE}/Contents/Resources/Tools/askpass"
chmod +x "${APP_BUNDLE}/Contents/MacOS/TalosOrbit" \
         "${APP_BUNDLE}/Contents/Resources/Tools/talos-orbit-engine" \
         "${APP_BUNDLE}/Contents/Resources/Tools/askpass"

cp -R "${ROOT_DIR}/app/Resources/TalosBall" "${APP_BUNDLE}/Contents/Resources/"
cp -R "${ROOT_DIR}/app/Resources/DevToolLogos" "${APP_BUNDLE}/Contents/Resources/"
cp -R "${ROOT_DIR}/app/Resources/AppIcons" "${APP_BUNDLE}/Contents/Resources/"
cp "${ROOT_DIR}/app/Resources/AppIcon.icns" "${APP_BUNDLE}/Contents/Resources/"
cp "${ROOT_DIR}/app/Resources/theme.json" "${APP_BUNDLE}/Contents/Resources/"

cp "${ROOT_DIR}/LICENSE" "${APP_BUNDLE}/Contents/Resources/LICENSE"

if [[ -n "${APPLE_SIGN_IDENTITY:-}" ]]; then
    echo "==> 4. 使用 Developer ID 签名 (${APPLE_SIGN_IDENTITY})"
    codesign --force --deep --options runtime --timestamp --sign "${APPLE_SIGN_IDENTITY}" "${APP_BUNDLE}"
else
    echo "==> 4. 执行本地 ad-hoc 签名（设置 APPLE_SIGN_IDENTITY 可切换正式 Developer ID 签名）"
    codesign --force --deep --sign - "${APP_BUNDLE}"
fi

echo "==> 5. 校验包体结构（确认零 Python/Bash/Go 残留）"
if find "${APP_BUNDLE}" -type f \( -name "*.py" -o -name "*.sh" \) | grep -q .; then
    echo "ERROR: 检测到脚本残留！" >&2
    exit 1
fi
du -sh "${APP_BUNDLE}"
echo "构建完成：${APP_BUNDLE}"
