#!/bin/sh
# One-line zero-dependency installer for Qi (鳍) on Linux x64 and macOS arm64.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
#
# Optional environment overrides:
#   QI_VERSION=0.6.0
#   QI_INSTALL_DIR="$HOME/.local/qi"
#   QI_BIN_DIR="$HOME/.local/bin"
#   QI_REPO="sulinaillqw-cpu/qi-language"

set -eu

QI_REPO="${QI_REPO:-sulinaillqw-cpu/qi-language}"
QI_INSTALL_DIR="${QI_INSTALL_DIR:-$HOME/.local/qi}"
QI_BIN_DIR="${QI_BIN_DIR:-$HOME/.local/bin}"
QI_VERSION="${QI_VERSION:-latest}"

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required command '$1' was not found in PATH" >&2
        exit 1
    fi
}

need_cmd curl
need_cmd tar

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS:$ARCH" in
    Linux:x86_64|Linux:amd64)
        TARGET="linux-x64"
        ;;
    Darwin:arm64|Darwin:aarch64)
        TARGET="macos-arm64"
        ;;
    *)
        echo "error: unsupported platform '$OS/$ARCH' (current official release bundles target windows-x64; linux-x64 cross-built binaries are verified on WSL2 in-repo)" >&2
        echo "hint: build from source on Windows x64 with: pwsh -NoProfile -File native_bootstrap/build-native.ps1 -Verify" >&2
        exit 1
        ;;
esac

if [ "$QI_VERSION" = "latest" ] || [ -z "$QI_VERSION" ]; then
    echo "Resolving latest Qi release from https://github.com/$QI_REPO ..."
    TAG="$(curl -fsSL -H 'User-Agent: qi-installer/0.7' "https://api.github.com/repos/$QI_REPO/releases/latest" \
        | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -z "$TAG" ]; then
        echo "error: failed to resolve latest release tag from GitHub API" >&2
        exit 1
    fi
else
    case "$QI_VERSION" in
        v*) TAG="$QI_VERSION" ;;
        *)  TAG="v$QI_VERSION" ;;
    esac
fi

CLEAN_VER="${TAG#v}"
BUNDLE_NAME="qi-enterprise-${CLEAN_VER}-${TARGET}"
ARCHIVE_NAME="${BUNDLE_NAME}.tar.gz"
BASE_URL="https://github.com/${QI_REPO}/releases/download/${TAG}"

TMP_DIR="$(mktemp -d)"
cleanup() {
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

echo "Downloading ${ARCHIVE_NAME} (${TAG})..."
curl -fsSL -H 'User-Agent: qi-installer/0.7' "${BASE_URL}/${ARCHIVE_NAME}" -o "${TMP_DIR}/${ARCHIVE_NAME}"
echo "Downloading SHA256SUMS.txt..."
curl -fsSL -H 'User-Agent: qi-installer/0.7' "${BASE_URL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"

EXPECTED_HASH="$(awk -v name="$ARCHIVE_NAME" '$2 == name || $2 == "*" name { print tolower($1); exit }' "${TMP_DIR}/SHA256SUMS.txt")"
if [ -z "$EXPECTED_HASH" ]; then
    echo "error: checksum entry for '${ARCHIVE_NAME}' not found in SHA256SUMS.txt" >&2
    exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_HASH="$(sha256sum "${TMP_DIR}/${ARCHIVE_NAME}" | awk '{ print tolower($1) }')"
elif command -v shasum >/dev/null 2>&1; then
    ACTUAL_HASH="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE_NAME}" | awk '{ print tolower($1) }')"
else
    echo "error: neither sha256sum nor shasum is available to verify archive integrity" >&2
    exit 1
fi

if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
    echo "error: SHA-256 mismatch for ${ARCHIVE_NAME}!" >&2
    echo "  expected: ${EXPECTED_HASH}" >&2
    echo "  actual  : ${ACTUAL_HASH}" >&2
    exit 1
fi
echo "SHA-256 verified: ${ACTUAL_HASH}"

mkdir -p "${TMP_DIR}/extract"
tar -xzf "${TMP_DIR}/${ARCHIVE_NAME}" -C "${TMP_DIR}/extract"

SOURCE_ROOT="${TMP_DIR}/extract/${BUNDLE_NAME}"
if [ ! -f "${SOURCE_ROOT}/bin/qi" ]; then
    echo "error: unexpected archive layout (missing ${BUNDLE_NAME}/bin/qi)" >&2
    exit 1
fi

rm -rf "${QI_INSTALL_DIR}"
mkdir -p "${QI_INSTALL_DIR}" "${QI_BIN_DIR}"
cp -R "${SOURCE_ROOT}/." "${QI_INSTALL_DIR}/"
chmod +x "${QI_INSTALL_DIR}/bin/qi"
ln -sf "${QI_INSTALL_DIR}/bin/qi" "${QI_BIN_DIR}/qi"

VER_OUT="$("${QI_BIN_DIR}/qi" --version)"
echo ""
echo "Qi (鳍) installed successfully!"
echo "  Version : ${VER_OUT}"
echo "  Binary  : ${QI_BIN_DIR}/qi -> ${QI_INSTALL_DIR}/bin/qi"
echo "  Home    : ${QI_INSTALL_DIR}"
echo ""

case ":${PATH}:" in
    *":${QI_BIN_DIR}:"*) ;;
    *)
        echo "Add Qi to your PATH by appending this line to your shell profile (~/.bashrc or ~/.zshrc):"
        echo "  export PATH=\"${QI_BIN_DIR}:\$PATH\""
        echo ""
        ;;
esac

echo "Quick start:"
echo "  qi repl                     # Start interactive REPL"
echo "  qi playground --open        # Launch zero-CDN web playground"
echo "  qi eval 'println(1 + 2)'    # Run an inline snippet"
