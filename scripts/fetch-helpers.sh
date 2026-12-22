#!/usr/bin/env bash
# Downloads the two helper programs Tandem bundles for a Mac or Linux build, checks each against its
# pinned SHA-256 and puts them where Tauri's externalBin expects them
# (app/src-tauri/binaries/<name>-<target>). The Windows build uses fetch-helpers.ps1.
# Run from the repository root:  bash scripts/fetch-helpers.sh aarch64-apple-darwin
set -euo pipefail
target="${1:?give the target, like aarch64-apple-darwin or x86_64-unknown-linux-gnu}"
bin="$(cd "$(dirname "$0")/.." && pwd)/app/src-tauri/binaries"
mkdir -p "$bin"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

sha() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
get() {
  curl -fsSL --retry 3 -o "$2" "$1"
  local got
  got="$(sha "$2")"
  if [ "$got" != "$3" ]; then
    echo "Checksum mismatch for $1: got $got, expected $3" >&2
    exit 1
  fi
}

# agent-desktop 1.4.1 and agent-browser 0.45.1 (both Apache-2.0, vercel-labs), the same versions
# as the Windows build.
case "$target" in
  aarch64-apple-darwin)
    ad=2954c39e95c9091092f3a7422be3c996cb272022dcc4e1bbe4ebb2263f61c038
    ab_file=agent-browser-darwin-arm64; ab=2d066f18d715ef7e89eb5bd4026cd2a266e9532c9e1dcd07fe018bdf87183fc7 ;;
  x86_64-apple-darwin)
    ad=d8d0b4705f353ac666c4ce775c72d2d196c16d63514aa75a36b6a903b9f77710
    ab_file=agent-browser-darwin-x64; ab=8bedfd15ffc822f171ea835272d2afb0524489ecbf1204ea4d52d8c8dcf17e7b ;;
  x86_64-unknown-linux-gnu)
    ad=c23fe4e4bcc59dc3775482a623c73c7984c62b2f8dd0ffdec0a92e6bebff6605
    ab_file=agent-browser-linux-x64; ab=02a8212b11c45807eea77cee4dd3cd394f5b7574106d3b7f9d289fc23b934603 ;;
  aarch64-unknown-linux-gnu)
    ad=f249f9fe0ed4018eca51803b10d59a97daf9187c18c86d6b7d395b39f7dadc06
    ab_file=agent-browser-linux-arm64; ab=dfb777dc8730ed24ddbb9f832265307d3027c302660a04bd6c83f60fc7dc78c3 ;;
  *)
    echo "No helpers are pinned for $target" >&2
    exit 1 ;;
esac

get "https://github.com/vercel-labs/agent-desktop/releases/download/v1.4.1/agent-desktop-v1.4.1-$target.tar.gz" "$tmp/ad.tar.gz" "$ad"
mkdir -p "$tmp/ad"
tar -xzf "$tmp/ad.tar.gz" -C "$tmp/ad"
exe="$(find "$tmp/ad" -type f -name agent-desktop | head -n 1)"
if [ -z "$exe" ]; then
  echo "agent-desktop was not in the archive" >&2
  exit 1
fi
cp "$exe" "$bin/agent-desktop-$target"
chmod 755 "$bin/agent-desktop-$target"

get "https://github.com/vercel-labs/agent-browser/releases/download/v0.45.1/$ab_file" "$bin/agent-browser-$target" "$ab"
chmod 755 "$bin/agent-browser-$target"
ls -l "$bin"
