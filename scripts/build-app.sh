#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

DEV_MODE=0
OUT_DIR=""
for arg in "$@"; do
    case "$arg" in
        --dev)
            DEV_MODE=1
            ;;
        -h|--help)
            echo "用法: $(basename "$0") [--dev] [OUT_DIR]"
            exit 0
            ;;
        *)
            if [[ -z "${OUT_DIR}" ]]; then
                OUT_DIR="$arg"
            else
                echo "未知或重复的输出目录参数: $arg" >&2
                exit 1
            fi
            ;;
    esac
done

# 未显式传参时每次新建独立目录，避免第二次运行撞上已存在的 .app。
if [[ -z "${OUT_DIR}" ]]; then
    OUT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/talos-orbit-dist.XXXXXX")"
fi

if [[ "${DEV_MODE}" -eq 1 ]]; then
    APP_BUNDLE="${OUT_DIR}/TALOS Orbit Dev.app"
else
    APP_BUNDLE="${OUT_DIR}/TALOS Orbit.app"
fi

CARGO_OUT="${CARGO_TARGET_DIR:-${ROOT_DIR}/engine/target}"
SWIFT_OUT="${ORBIT_SWIFT_BUILD_DIR:-${ROOT_DIR}/app/.build}"

echo "==> 1. 构建 Rust 单二进制引擎 (release)"
(cd "${ROOT_DIR}/engine" && cargo build --release --locked)

echo "==> 2. 构建 SwiftUI 客户端 (release)"
# 发布包不保留指向构建机的 Swift 调试路径。
(cd "${ROOT_DIR}/app" && swift build --scratch-path "${SWIFT_OUT}" -c release -debug-info-format none \
    -Xswiftc -file-prefix-map -Xswiftc "$(pwd -P)=Orbit")

echo "==> 3. 组装 macOS .app 包 -> ${APP_BUNDLE}"
if [[ -e "${APP_BUNDLE}" ]]; then
    echo "构建输出目录已存在，请指定新的输出路径。" >&2
    exit 1
fi
mkdir -p "${APP_BUNDLE}/Contents/MacOS"
mkdir -p "${APP_BUNDLE}/Contents/Resources/Tools"

cp "${ROOT_DIR}/app/Info.plist" "${APP_BUNDLE}/Contents/Info.plist"
if [[ "${DEV_MODE}" -eq 1 ]]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier local.talos.orbit.dev" "${APP_BUNDLE}/Contents/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleName TALOS Orbit Dev" "${APP_BUNDLE}/Contents/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleDisplayName TALOS Orbit Dev" "${APP_BUNDLE}/Contents/Info.plist"
fi
cp "${SWIFT_OUT}/release/TalosOrbit" "${APP_BUNDLE}/Contents/MacOS/TalosOrbit"
cp "${CARGO_OUT}/release/talos-orbit-engine" "${APP_BUNDLE}/Contents/Resources/Tools/talos-orbit-engine"
chmod +x "${APP_BUNDLE}/Contents/MacOS/TalosOrbit" \
         "${APP_BUNDLE}/Contents/Resources/Tools/talos-orbit-engine"

cp -R "${ROOT_DIR}/app/Resources/TalosBall" "${APP_BUNDLE}/Contents/Resources/"
cp -R "${ROOT_DIR}/app/Resources/DevToolLogos" "${APP_BUNDLE}/Contents/Resources/"
cp -R "${ROOT_DIR}/app/Resources/AppIcons" "${APP_BUNDLE}/Contents/Resources/"
cp "${ROOT_DIR}/app/Resources/AppIcon.icns" "${APP_BUNDLE}/Contents/Resources/"
cp "${ROOT_DIR}/app/Resources/theme.json" "${APP_BUNDLE}/Contents/Resources/"

cp "${ROOT_DIR}/LICENSE" "${APP_BUNDLE}/Contents/Resources/LICENSE"
if [[ -f "${ROOT_DIR}/PRIVACY.md" ]]; then
    cp "${ROOT_DIR}/PRIVACY.md" "${APP_BUNDLE}/Contents/Resources/PRIVACY.md"
fi
cp "${ROOT_DIR}/app/Resources/Rust-Licenses.txt" "${APP_BUNDLE}/Contents/Resources/Rust-Licenses.txt"

# Tools 位于 Resources 下，须显式先签署 Rust 引擎，再封装外层应用。
SIGN=(--force --options runtime)
if [[ -n "${APPLE_SIGN_IDENTITY:-}" ]]; then
    echo "==> 4. 使用 Developer ID 签名 (${APPLE_SIGN_IDENTITY})"
    SIGN+=(--timestamp --sign "${APPLE_SIGN_IDENTITY}")
else
    DEV_ID="$("${ROOT_DIR}/scripts/setup-signing.sh" --print-identity 2>/dev/null || true)"
    if [[ -n "${DEV_ID}" ]]; then
        echo "==> 4. 使用本地稳定开发证书签名 (${DEV_ID})"
        SIGN+=(--sign "${DEV_ID}")
    else
        echo "==> 4. 使用本地 ad-hoc 签名和强化运行时"
        SIGN+=(--sign -)
    fi
fi
ENGINE_BIN="${APP_BUNDLE}/Contents/Resources/Tools/talos-orbit-engine"
codesign "${SIGN[@]}" "${ENGINE_BIN}"
codesign "${SIGN[@]}" "${APP_BUNDLE}"
codesign --verify --strict --verbose=2 "${ENGINE_BIN}"
codesign --verify --deep --strict --verbose=2 "${APP_BUNDLE}"
for binary in "${ENGINE_BIN}" "${APP_BUNDLE}"; do
    codesign -dvv "${binary}" 2>&1 | grep -E 'flags=.*runtime' >/dev/null
done

echo "==> 5. 校验包体结构（确认零 Python/Shell/Go 源码残留）"
if find "${APP_BUNDLE}" -type f \( -name "*.py" -o -name "*.sh" -o -name "*.bash" -o -name "*.go" \) | grep -q .; then
    echo "ERROR: 检测到脚本残留！" >&2
    exit 1
fi
du -sh "${APP_BUNDLE}"
echo "构建完成：${APP_BUNDLE}"
