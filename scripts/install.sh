#!/usr/bin/env sh
set -eu

REPO="WolCarlos/wol-popup-secrets-to-ai"
VERSION="${1:-latest}"
INSTALL_DIR="${WOL_INSTALL_DIR:-$HOME/.local/bin}"
BASE="https://github.com/$REPO/releases"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) TARGET="x86_64-unknown-linux-gnu" ;;
  Darwin-arm64) TARGET="aarch64-apple-darwin" ;;
  Darwin-x86_64) TARGET="x86_64-apple-darwin" ;;
  *) echo "Unsupported platform: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

if [ "$VERSION" = "latest" ]; then
  ASSET_BASE="$BASE/latest/download"
else
  ASSET_BASE="$BASE/download/$VERSION"
fi

ARCHIVE="wol-popup-secrets-to-ai-$TARGET.tar.gz"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT INT TERM
curl -fsSL "$ASSET_BASE/$ARCHIVE" -o "$TMP/$ARCHIVE"
curl -fsSL "$ASSET_BASE/SHA256SUMS" -o "$TMP/SHA256SUMS"

EXPECTED="$(awk -v file="$ARCHIVE" '$2 == file {print $1}' "$TMP/SHA256SUMS")"
if [ -z "$EXPECTED" ]; then
  echo "Checksum entry not found for $ARCHIVE" >&2
  exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "$TMP/$ARCHIVE" | awk '{print $1}')"
else
  ACTUAL="$(shasum -a 256 "$TMP/$ARCHIVE" | awk '{print $1}')"
fi
[ "$EXPECTED" = "$ACTUAL" ] || { echo "Checksum mismatch" >&2; exit 1; }

if command -v cosign >/dev/null 2>&1; then
  curl -fsSL "$ASSET_BASE/$ARCHIVE.sig" -o "$TMP/$ARCHIVE.sig"
  curl -fsSL "$ASSET_BASE/$ARCHIVE.pem" -o "$TMP/$ARCHIVE.pem"
  cosign verify-blob \
    --signature "$TMP/$ARCHIVE.sig" \
    --certificate "$TMP/$ARCHIVE.pem" \
    --certificate-identity-regexp "https://github.com/$REPO/" \
    --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
    "$TMP/$ARCHIVE"
else
  echo "cosign not found: SHA-256 verified; signature verification skipped" >&2
fi

tar -xzf "$TMP/$ARCHIVE" -C "$TMP"
mkdir -p "$INSTALL_DIR"
install -m 755 "$TMP/wol-popup-secrets-to-ai" "$INSTALL_DIR/wol-popup-secrets-to-ai"
echo "Installed $INSTALL_DIR/wol-popup-secrets-to-ai"
echo "Add $INSTALL_DIR to PATH if needed, then run: wol-popup-secrets-to-ai setup --help"
