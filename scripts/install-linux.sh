#!/usr/bin/env bash
set -euo pipefail

FROM_RELEASE=0
RELEASE_TAG=""
for arg in "$@"; do
    case "$arg" in
        --from-release) FROM_RELEASE=1 ;;
        --tag=*) RELEASE_TAG="${arg#*=}"; FROM_RELEASE=1 ;;
        -h|--help)
            echo "Usage: $0 [--from-release] [--tag=<release-tag>]"
            exit 0
            ;;
        *)
            echo "Unknown argument: $arg" >&2
            exit 1
            ;;
    esac
done

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
root_dir=$(cd -- "$script_dir/.." && pwd)
tmp_dir=""
cleanup() {
    if [[ -n "$tmp_dir" && -d "$tmp_dir" ]]; then
        rm -rf "$tmp_dir"
    fi
}
trap cleanup EXIT

find_local_root() {
    if [[ -f "$script_dir/hopscot" && -x "$script_dir/hopscot" ]]; then
        echo "$script_dir"
    elif [[ -f "$root_dir/target/release/hopscot" && -x "$root_dir/target/release/hopscot" ]]; then
        echo "$root_dir"
    else
        return 1
    fi
}

payload_dir=""
if [[ "$FROM_RELEASE" -eq 0 ]] && payload_dir=$(find_local_root); then
    :
else
    arch=$(uname -m)
    case "$arch" in
        x86_64|amd64) asset_name="hopscot-linux-x86_64.tar.gz" ;;
        aarch64|arm64) asset_name="hopscot-linux-arm64.tar.gz" ;;
        *)
            echo "Unsupported Linux architecture for prebuilt binary: $arch" >&2
            exit 1
            ;;
    esac
    tmp_dir=$(mktemp -d)
    api_url="https://api.github.com/repos/revanthlol/hopscot/releases"
    if [[ -n "$RELEASE_TAG" ]]; then
        api_url="https://api.github.com/repos/revanthlol/hopscot/releases/tags/$RELEASE_TAG"
    fi
    download_url=$(python3 - "$api_url" "$asset_name" <<'PY'
import json, sys, urllib.request
api_url, asset_name = sys.argv[1], sys.argv[2]
req = urllib.request.Request(api_url, headers={"User-Agent": "Hopscot-Installer"})
with urllib.request.urlopen(req, timeout=20) as resp:
    data = json.load(resp)
releases = data if isinstance(data, list) else [data]
for rel in releases:
    for asset in rel.get("assets", []):
        if asset.get("name") == asset_name:
            print(asset["browser_download_url"])
            sys.exit(0)
sys.exit(1)
PY
    ) || {
        echo "Could not find $asset_name on GitHub Releases." >&2
        exit 1
    }
    echo "Downloading $asset_name..."
    curl -fL "$download_url" -o "$tmp_dir/$asset_name"
    tar -xzf "$tmp_dir/$asset_name" -C "$tmp_dir"
    payload_dir=$(dirname "$(find "$tmp_dir" -maxdepth 3 -type f -name 'hopscot' | head -n1)")
fi

if [[ -f "$payload_dir/hopscot" && -x "$payload_dir/hopscot" ]]; then
    binary="$payload_dir/hopscot"
elif [[ -f "$payload_dir/target/release/hopscot" && -x "$payload_dir/target/release/hopscot" ]]; then
    binary="$payload_dir/target/release/hopscot"
else
    echo "Hopscot binary not found." >&2
    exit 1
fi

ui_binary=""
if [[ -f "$payload_dir/hopscot-ui" && -x "$payload_dir/hopscot-ui" ]]; then
    ui_binary="$payload_dir/hopscot-ui"
elif [[ -f "$payload_dir/hopscot-ui/target/release/hopscot-ui" && -x "$payload_dir/hopscot-ui/target/release/hopscot-ui" ]]; then
    ui_binary="$payload_dir/hopscot-ui/target/release/hopscot-ui"
fi

desktop_src=$(find "$payload_dir" -maxdepth 2 -name 'io.github.revanthlol.Hopscot.desktop' | head -n1)
icon_src=$(find "$payload_dir" -maxdepth 3 -name 'io.github.revanthlol.Hopscot.svg' | head -n1)
license_src="$payload_dir/LICENSE"
readme_src=$(find "$payload_dir" -maxdepth 2 -name 'README.md' | head -n1)

install -Dm755 "$binary" "$HOME/.local/bin/hopscot"
desktop_exec="$HOME/.local/bin/hopscot"
if [[ -n "$ui_binary" ]]; then
    install -Dm755 "$ui_binary" "$HOME/.local/bin/hopscot-ui"
    desktop_exec="$HOME/.local/bin/hopscot-ui"
fi
if [[ -n "$icon_src" ]]; then
    install -Dm644 "$icon_src" "$HOME/.local/share/icons/hicolor/scalable/apps/io.github.revanthlol.Hopscot.svg"
fi
if [[ -f "$license_src" ]]; then
    install -Dm644 "$license_src" "$HOME/.local/share/hopscot/LICENSE"
fi
if [[ -n "$readme_src" ]]; then
    install -Dm644 "$readme_src" "$HOME/.local/share/hopscot/SOURCE-README.md"
fi

if [[ -n "$desktop_src" ]]; then
    mkdir -p "$HOME/.local/share/applications"
    python3 - "$desktop_src" "$desktop_exec" "$HOME/.local/share/applications/io.github.revanthlol.Hopscot.desktop" <<'PY'
from pathlib import Path
import sys
source, binary, output = sys.argv[1:]
escaped = binary.replace('\\', '\\\\').replace('"', '\\"').replace('`', '\\`').replace('$', '\\$').replace('%', '%%')
lines = Path(source).read_text().splitlines()
Path(output).write_text('\n'.join(f'Exec="{escaped}"' if line.startswith('Exec=') else line for line in lines) + '\n', encoding='utf-8')
PY
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database "$HOME/.local/share/applications"
    fi
fi

mkdir -p "$HOME/.config/systemd/user"
cat > "$HOME/.config/systemd/user/hopscot.service" <<EOF
[Unit]
Description=Hopscot
After=graphical-session.target
BindsTo=graphical-session.target

[Service]
ExecStart=%h/.local/bin/hopscot daemon
Restart=on-failure

[Install]
WantedBy=graphical-session.target
EOF

if command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; then
    systemctl --user daemon-reload || true
fi

configure_firewall() {
    if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q "Status: active"; then
        if [ -t 0 ]; then
            printf "Allow Hopscot LAN ports (4242/udp, 4242/tcp, 4243/udp) in ufw? [Y/n] "
            read -r reply
            case "$reply" in
                [nN]*) echo "Skipped ufw rules. Run: sudo ufw allow 4242/udp && sudo ufw allow 4242/tcp && sudo ufw allow 4243/udp" ;;
                *) sudo ufw allow 4242/udp comment 'Hopscot input' && sudo ufw allow 4242/tcp comment 'Hopscot file transfer' && sudo ufw allow 4243/udp comment 'Hopscot pairing' || true ;;
            esac
        else
            echo "ufw is active; allow Hopscot ports if needed: sudo ufw allow 4242/udp && sudo ufw allow 4242/tcp && sudo ufw allow 4243/udp"
        fi
    elif command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
        if [ -t 0 ]; then
            printf "Allow Hopscot LAN ports (4242/udp, 4242/tcp, 4243/udp) in firewalld? [Y/n] "
            read -r reply
            case "$reply" in
                [nN]*) echo "Skipped firewalld rules. Run: sudo firewall-cmd --permanent --add-port=4242/udp --add-port=4242/tcp --add-port=4243/udp && sudo firewall-cmd --reload" ;;
                *) sudo firewall-cmd --permanent --add-port=4242/udp --add-port=4242/tcp --add-port=4243/udp && sudo firewall-cmd --reload || true ;;
            esac
        else
            echo "firewalld is active; allow Hopscot ports if needed: sudo firewall-cmd --permanent --add-port=4242/udp --add-port=4242/tcp --add-port=4243/udp && sudo firewall-cmd --reload"
        fi
    fi
}

configure_firewall

echo "Installed $HOME/.local/bin/hopscot and user unit ~/.config/systemd/user/hopscot.service."
echo "No autostart enabled. Existing configuration and pairing identity were preserved."
echo "Launch GUI: $HOME/.local/bin/hopscot"
