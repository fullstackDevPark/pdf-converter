#!/usr/bin/env bash
# 현재 OS/CPU에 맞는 pdfium 동적 라이브러리를 src-tauri/resources/pdfium 에 내려받는다.
# 출처: https://github.com/bblanchon/pdfium-binaries
# 기본값은 이 프로젝트에서 검증한 버전. PDFIUM_VERSION=latest 또는 다른 릴리스 태그로 바꿀 수 있다.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/src-tauri/resources/pdfium"
version="${PDFIUM_VERSION:-chromium/8206}"

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  asset=pdfium-mac-arm64;  lib=lib/libpdfium.dylib ;;
  Darwin-x86_64) asset=pdfium-mac-x64;    lib=lib/libpdfium.dylib ;;
  Linux-x86_64)  asset=pdfium-linux-x64;  lib=lib/libpdfium.so ;;
  Linux-aarch64) asset=pdfium-linux-arm64; lib=lib/libpdfium.so ;;
  MINGW*-x86_64|MSYS*-x86_64) asset=pdfium-win-x64; lib=bin/pdfium.dll ;;
  *) echo "지원하지 않는 플랫폼: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

if [ "$version" = latest ]; then
  url="https://github.com/bblanchon/pdfium-binaries/releases/latest/download/$asset.tgz"
else
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/${version//\//%2F}/$asset.tgz"
fi

tmp="$(mktemp -d "${TMPDIR:-/tmp}/pdfium.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
echo "내려받는 중: $url"
curl -fsSL "$url" -o "$tmp/pdfium.tgz"
tar -xzf "$tmp/pdfium.tgz" -C "$tmp"
mkdir -p "$dest"
cp "$tmp/$lib" "$dest/"
cp "$tmp/LICENSE" "$dest/PDFIUM_LICENSE" 2>/dev/null || true
cat "$tmp/VERSION" 2>/dev/null || true
echo "완료: $dest/$(basename "$lib")"
