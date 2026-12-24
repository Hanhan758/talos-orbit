#!/usr/bin/env bash
set -euo pipefail

TALOS_DEV_CERT_NAME="${TALOS_DEV_CERT_NAME:-TALOS Local Dev}"

display_path() {
    local p="$1"
    if [[ -n "${HOME:-}" && "$p" == "${HOME}"* ]]; then
        printf '~%s\n' "${p#"${HOME}"}"
    else
        printf '%s\n' "$p"
    fi
}

usage() {
    cat <<EOF
用法: $(basename "$0") <--print-identity | --check | --dry-run | --setup>

选项:
  --print-identity, --check  只读查找有效代码签名身份（优先 APPLE_SIGN_IDENTITY，其次 "${TALOS_DEV_CERT_NAME}"）
  --dry-run                  在系统临时目录生成自签名代码签名测试证书并校验 EKU，不写钥匙串、不删临时目录
  --setup                    在系统临时目录生成 "${TALOS_DEV_CERT_NAME}" 开发代码签名证书并导入当前用户登录钥匙串
  -h, --help                 显示此帮助
EOF
}

find_local_identity() {
    if [[ -n "${APPLE_SIGN_IDENTITY:-}" ]]; then
        printf '%s\n' "${APPLE_SIGN_IDENTITY}"
        return 0
    fi

    local raw
    raw="$(/usr/bin/security find-identity -v -p codesigning 2>/dev/null || true)"
    if [[ -z "${raw}" ]]; then
        return 1
    fi

    local matches count first_hash
    matches="$(printf '%s\n' "${raw}" | /usr/bin/awk -v target="${TALOS_DEV_CERT_NAME}" '
        /^[[:space:]]*[0-9]+\)[[:space:]]+[0-9A-Fa-f]{40}[[:space:]]+"/ && !/CSSMERR_/ {
            q1 = index($0, "\"")
            if (q1 > 0) {
                rest = substr($0, q1 + 1)
                q2 = index(rest, "\"")
                if (q2 > 0) {
                    name = substr(rest, 1, q2 - 1)
                    if (name == target) {
                        print $2
                    }
                }
            }
        }
    ')"

    if [[ -z "${matches}" ]]; then
        return 1
    fi

    count="$(printf '%s\n' "${matches}" | /usr/bin/awk 'NF { c++ } END { print c + 0 }')"
    first_hash="$(printf '%s\n' "${matches}" | /usr/bin/awk 'NF { print $1; exit }')"
    if [[ "${count}" -eq 1 ]]; then
        printf '%s\n' "${TALOS_DEV_CERT_NAME}"
        return 0
    elif [[ -n "${first_hash}" ]]; then
        printf '%s\n' "${first_hash}"
        return 0
    fi
    return 1
}

write_openssl_config() {
    local cfg_path="$1"
    cat > "${cfg_path}" <<EOF
[ req ]
default_bits       = 2048
distinguished_name = req_dn
x509_extensions    = v3_codesign
prompt             = no

[ req_dn ]
CN = ${TALOS_DEV_CERT_NAME}
O  = TALOS Local Development

[ v3_codesign ]
basicConstraints       = critical,CA:FALSE
keyUsage               = critical,digitalSignature
extendedKeyUsage       = critical,codeSigning
subjectKeyIdentifier   = hash
authorityKeyIdentifier = keyid,issuer
EOF
}

verify_codesign_cert() {
    local crt_path="$1"
    local text
    text="$(/usr/bin/openssl x509 -in "${crt_path}" -noout -text)"
    if ! printf '%s\n' "${text}" | /usr/bin/grep -q "Digital Signature"; then
        echo "ERROR: 证书缺少 Digital Signature keyUsage。" >&2
        return 1
    fi
    if ! printf '%s\n' "${text}" | /usr/bin/grep -q "Code Signing"; then
        echo "ERROR: 证书缺少 Code Signing extendedKeyUsage。" >&2
        return 1
    fi
    return 0
}

run_dry_run() {
    local work_dir
    work_dir="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/talos-orbit-sign-dryrun.XXXXXX")"
    /bin/chmod 700 "${work_dir}"

    local cfg="${work_dir}/codesign.cnf"
    local key="${work_dir}/dev.key"
    local crt="${work_dir}/dev.crt"

    write_openssl_config "${cfg}"
    /usr/bin/openssl req -x509 -newkey rsa:2048 -sha256 -nodes \
        -keyout "${key}" \
        -out "${crt}" \
        -days 3650 \
        -config "${cfg}" >/dev/null 2>&1
    /bin/chmod 600 "${key}" "${crt}"

    verify_codesign_cert "${crt}"

    local subject fingerprint
    subject="$(/usr/bin/openssl x509 -in "${crt}" -noout -subject)"
    fingerprint="$(/usr/bin/openssl x509 -in "${crt}" -noout -fingerprint -sha256)"
    echo "OK: 本地代码签名证书 dry-run 校验通过（未写入系统钥匙串）"
    echo "  证书名称 : ${TALOS_DEV_CERT_NAME}"
    echo "  证书主题 : ${subject}"
    echo "  证书指纹 : ${fingerprint}"
    echo "  扩展用途 : Digital Signature + Code Signing (critical)"
    echo "  输出目录 : $(display_path "${work_dir}")"
}

run_setup() {
    local existing
    if existing="$(find_local_identity)"; then
        echo "已检测到可用的本地代码签名身份：${existing}"
        return 0
    fi

    local work_dir
    work_dir="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/talos-orbit-sign-setup.XXXXXX")"
    /bin/chmod 700 "${work_dir}"

    local cfg="${work_dir}/codesign.cnf"
    local key="${work_dir}/dev.key"
    local crt="${work_dir}/dev.crt"
    local p12="${work_dir}/dev.p12"
    local pass
    pass="$(/usr/bin/openssl rand -hex 24)"

    write_openssl_config "${cfg}"
    /usr/bin/openssl req -x509 -newkey rsa:2048 -sha256 -nodes \
        -keyout "${key}" \
        -out "${crt}" \
        -days 3650 \
        -config "${cfg}" >/dev/null 2>&1
    /bin/chmod 600 "${key}" "${crt}"

    verify_codesign_cert "${crt}"

    /usr/bin/openssl pkcs12 -export \
        -out "${p12}" \
        -inkey "${key}" \
        -in "${crt}" \
        -name "${TALOS_DEV_CERT_NAME}" \
        -passout "pass:${pass}" >/dev/null 2>&1
    /bin/chmod 600 "${p12}"

    local keychain="${HOME}/Library/Keychains/login.keychain-db"
    if [[ ! -f "${keychain}" ]]; then
        keychain="$(/usr/bin/security login-keychain | /usr/bin/tr -d '[:space:]"')"
    fi

    /usr/bin/security import "${p12}" \
        -k "${keychain}" \
        -P "${pass}" \
        -T /usr/bin/codesign >/dev/null

    echo "已导入开发代码签名证书：${TALOS_DEV_CERT_NAME}"
    echo "若首次用于 codesign 尚未信任，可在「钥匙串访问」中将该证书的代码签名策略设为始终信任。"
    echo "临时证书目录保留于：$(display_path "${work_dir}")"
}

MODE="${1:---help}"
case "${MODE}" in
    --print-identity|--check)
        find_local_identity
        ;;
    --dry-run)
        run_dry_run
        ;;
    --setup)
        run_setup
        ;;
    -h|--help)
        usage
        ;;
    *)
        echo "未知参数: ${MODE}" >&2
        usage >&2
        exit 2
        ;;
esac
