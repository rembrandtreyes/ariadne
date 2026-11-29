#!/usr/bin/env bash
set -euo pipefail

# Ariadne installer for macOS and Linux. Windows: install.ps1.
#
#   curl -fsSL https://raw.githubusercontent.com/rembrandtreyes/ariadne/main/install.sh | bash
#
# Downloads the release binary for this machine, checks it against the
# release's checksums.txt, and puts it in INSTALL_DIR. Without a release
# for this platform it builds from source.
#
# Environment:
#   INSTALL_DIR            where the binary goes (default /usr/local/bin)
#   ARIADNE_VERSION        release to install, without the `v` (default: latest)
#   ARIADNE_DOWNLOAD_BASE  where the release files are: a URL, or a local
#                          directory holding them (used to try a release
#                          before it is published)

REPO="rembrandtreyes/ariadne"
INSTALL_DIR="${INSTALL_DIR:-/usr/local/bin}"

target_triple() {
    local os arch
    case "$(uname -s)" in
        Darwin) os="apple-darwin" ;;
        Linux)  os="unknown-linux-gnu" ;;
        *)      echo "Error: unsupported OS: $(uname -s). On Windows use install.ps1." >&2; exit 1 ;;
    esac
    case "$(uname -m)" in
        x86_64|amd64)  arch="x86_64" ;;
        arm64|aarch64) arch="aarch64" ;;
        *)             echo "Error: unsupported architecture: $(uname -m)" >&2; exit 1 ;;
    esac
    echo "${arch}-${os}"
}

# fetch <name> <destination>: one release file, from a URL or a directory.
fetch() {
    local name="$1" dest="$2"
    case "$BASE" in
        http://*|https://*) curl -fsSL "$BASE/$name" -o "$dest" 2>/dev/null ;;
        *)                  cp "${BASE#file://}/$name" "$dest" 2>/dev/null ;;
    esac
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

main() {
    echo "Installing Ariadne..."
    local target asset version
    target="$(target_triple)"
    asset="ariadne-${target}.tar.gz"

    version="${ARIADNE_VERSION:-}"
    if [ -z "$version" ] && [ -z "${ARIADNE_DOWNLOAD_BASE:-}" ]; then
        version=$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" 2>/dev/null \
            | grep '"tag_name"' | sed -E 's/.*"v?([^"]+)".*/\1/' || echo "")
    fi
    BASE="${ARIADNE_DOWNLOAD_BASE:-https://github.com/${REPO}/releases/download/v${version}}"

    # Global, so the exit trap can still see it once `main` has returned.
    WORK=$(mktemp -d)
    trap 'rm -rf "$WORK"' EXIT
    local work="$WORK"

    if { [ -n "$version" ] || [ -n "${ARIADNE_DOWNLOAD_BASE:-}" ]; } && fetch "$asset" "$work/$asset"; then
        if ! fetch "checksums.txt" "$work/checksums.txt"; then
            echo "Error: the release has no checksums.txt; refusing to install an unchecked binary." >&2
            exit 1
        fi
        local wanted got
        wanted=$(grep " $asset\$" "$work/checksums.txt" | cut -d' ' -f1 || true)
        got=$(sha256_of "$work/$asset")
        if [ -z "$wanted" ] || [ "$wanted" != "$got" ]; then
            echo "Error: checksum mismatch for $asset" >&2
            echo "  expected: ${wanted:-<not listed>}" >&2
            echo "  got:      $got" >&2
            exit 1
        fi
        echo "Checksum verified: $asset"
        tar -xzf "$work/$asset" -C "$work"
        install_binary "$work/ariadne"
        return
    fi

    echo "No release binary for ${target}; building from source."
    build_from_source "$work"
}

build_from_source() {
    local work="$1"
    if ! command -v cargo >/dev/null 2>&1; then
        echo "Rust not found. Installing via rustup..."
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        # shellcheck disable=SC1091
        source "$HOME/.cargo/env"
    fi
    echo "Building from source (a few minutes)..."
    git clone --depth 1 "https://github.com/${REPO}.git" "$work/ariadne"
    (cd "$work/ariadne" && cargo build --release)
    install_binary "$work/ariadne/target/release/ariadne"
}

install_binary() {
    local bin="$1"
    mkdir -p "$INSTALL_DIR" 2>/dev/null || true
    if [ -w "$INSTALL_DIR" ]; then
        install -m 755 "$bin" "$INSTALL_DIR/ariadne"
    else
        echo "Need sudo to install to $INSTALL_DIR"
        sudo install -m 755 "$bin" "$INSTALL_DIR/ariadne"
    fi

    echo ""
    echo "ariadne installed to ${INSTALL_DIR}/ariadne"
    echo ""
    echo "  Next, in your project:"
    echo "    ariadne install      # sets up your coding agent and builds the index"
    echo ""
}

main
