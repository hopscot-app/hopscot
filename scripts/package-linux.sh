#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
case "${1:-$(uname -m)}" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) echo "Unsupported Linux architecture." >&2; exit 1 ;;
esac
daemon=${2:-target/release/hopscot}
gui=${3:-hopscot-ui/target/release/hopscot-ui}
name="hopscot-linux-$arch"
app_id=io.github.revanthlol.Hopscot
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

install -Dm755 "$daemon" "$stage/$name/hopscot"
install -Dm755 "$gui" "$stage/$name/hopscot-ui"
install -m755 scripts/install-linux.sh "$stage/$name/"
install -m644 LICENSE README.md "$app_id.desktop" "resources/$app_id.svg" service/hopscot.service "$stage/$name/"
mkdir -p dist
tar -czf "dist/$name.tar.gz" -C "$stage" "$name"
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
