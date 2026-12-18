#!/usr/bin/env bash
set -euo pipefail

die() { printf '%s\n' "$*" >&2; exit 1; }

tag=
from_release=false
uninstall=false
for arg in "$@"; do
    case "$arg" in
        --tag=*) tag=${arg#*=}; from_release=true ;;
        --from-release) from_release=true ;;
        --uninstall) uninstall=true ;;
        -h|--help)
            echo "Usage: install-linux.sh [--from-release | --tag=TAG | --uninstall]"
            exit 0 ;;
        *) die "Unknown option: $arg" ;;
    esac
done
[[ $(uname -s) == Linux ]] || die "This installer runs on Linux."
[[ $EUID != 0 ]] || die "Run the installer as your desktop user."
[[ -z $tag || $tag =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "Invalid release tag."

bin="$HOME/.local/bin"
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
config=${XDG_CONFIG_HOME:-"$HOME/.config"}
app_id=io.github.revanthlol.Hopscot
app="$data/hopscot"
entry="$data/applications/$app_id.desktop"
icon="$data/icons/hicolor/scalable/apps/$app_id.svg"
unit="$config/systemd/user/hopscot.service"
downloads=
version=

cleanup() {
    if [[ -n $version && $(readlink "$app/current" || true) != "${version##*/}" ]]; then
        rm -rf -- "$version"
    fi
    if [[ -n $downloads ]]; then
        rm -rf -- "$downloads"
    fi
}
trap cleanup EXIT

installed_pids() {
    local name=$1 pid exe
    for pid in $(pgrep -u "$EUID" -x "$name" || true); do
        exe=$(readlink "/proc/$pid/exe" || true)
        case "${exe%" (deleted)"}" in
            "$bin_dir/$name"|"$app_dir"/version.*/"$name") printf '%s\n' "$pid" ;;
        esac
    done
}

stop_installed() {
    local name=$1 signal=$2 pid attempt
    for pid in $(installed_pids "$name"); do
        kill "-$signal" "$pid" 2>/dev/null || true
    done
    for ((attempt = 0; attempt < 50; attempt++)); do
        [[ -z $(installed_pids "$name") ]] && return
        sleep 0.1
    done
    die "Could not stop $name. Close it and retry setup."
}

mkdir -p -- "$app"
exec 9>"$app/.install.lock"
flock -n 9 || die "A Hopscot setup is already running."
app_dir=$(realpath -- "$app")
bin_dir=$(realpath -m -- "$bin")

previous=$(readlink "$app/current" || true)
if $uninstall; then
    [[ $previous == version.* && $previous != */* ]] || die "No packaged Hopscot installation was found."
    stop_installed hopscot-ui TERM
    # SIGINT follows the daemon's input and file-transfer shutdown path.
    stop_installed hopscot INT
    if command -v systemctl >/dev/null; then
        fragment=$(systemctl --user show --property=FragmentPath --value hopscot.service 2>/dev/null || true)
        if [[ $fragment -ef $unit ]]; then
            systemctl --user disable --now hopscot.service
        fi
    fi
    for executable in hopscot hopscot-ui; do
        if [[ $(readlink "$bin/$executable" || true) == "$app/current/$executable" ]]; then
            rm -- "$bin/$executable"
        fi
    done
    rm -f -- "$entry" "$icon" "$unit" "$app/current"
    rm -rf -- "$app/$previous"
    if command -v systemctl >/dev/null; then
        systemctl --user daemon-reload 2>/dev/null || true
    fi
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database "$data/applications"
    fi
    echo "Uninstalled Hopscot. Pairing and preferences are preserved."
    exit 0
fi

payload=
if ! $from_release && [[ -n ${BASH_SOURCE[0]:-} ]]; then
    script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
    if [[ -x $script_dir/hopscot && -x $script_dir/hopscot-ui ]]; then
        payload=$script_dir
    else
        checkout=$(cd -- "$script_dir/.." && pwd)
    fi
fi
if [[ -n $payload ]]; then
    daemon="$payload/hopscot"
    gui="$payload/hopscot-ui"
elif [[ -n ${checkout:-} && -x $checkout/target/release/hopscot && -x $checkout/hopscot-ui/target/release/hopscot-ui ]]; then
    daemon="$checkout/target/release/hopscot"
    gui="$checkout/hopscot-ui/target/release/hopscot-ui"
    payload=$checkout
else
    case $(uname -m) in
        x86_64) name=hopscot-linux-x86_64 ;;
        aarch64) name=hopscot-linux-arm64 ;;
        *) die "This Linux architecture has no prebuilt Hopscot package." ;;
    esac
    base=https://github.com/hopscot-app/hopscot/releases
    if [[ -n $tag ]]; then
        base="$base/download/$tag"
    else
        base="$base/latest/download"
    fi
    downloads=$(mktemp -d)
    asset="$name.tar.gz"
    for file in "$asset" "$asset.sha256"; do
        curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
            "$base/$file" -o "$downloads/$file"
    done
    read -r expected _ < "$downloads/$asset.sha256"
    read -r actual _ < <(sha256sum "$downloads/$asset")
    [[ $expected =~ ^[a-fA-F0-9]{64}$ && ${expected,,} == "$actual" ]] || die "Hopscot package checksum mismatch."
    tar --no-same-owner --no-same-permissions -xzf "$downloads/$asset" -C "$downloads"
    payload="$downloads/$name"
    daemon="$payload/hopscot"
    gui="$payload/hopscot-ui"
fi

icon_source="$payload/$app_id.svg"
unit_source="$payload/hopscot.service"
if [[ -n ${checkout:-} && $payload == "$checkout" ]]; then
    icon_source="$checkout/resources/$app_id.svg"
    unit_source="$checkout/service/hopscot.service"
fi
version=$(mktemp -d "$app/version.XXXXXXXX")
install -m755 "$daemon" "$gui" "$version/"
install -m644 "$payload/LICENSE" "$payload/README.md" "$version/"
install -m644 "$icon_source" "$version/$app_id.svg"
mkdir -p -- "$bin" "$(dirname -- "$entry")" "$(dirname -- "$unit")"
python3 - "$payload/$app_id.desktop" "$version/$app_id.desktop" "$app/current/hopscot-ui" <<'PY'
import sys
from pathlib import Path

template, destination, executable = map(str, sys.argv[1:])
escaped = executable.replace("\\", "\\\\").replace('"', '\\"').replace("`", "\\`").replace("$", "\\$").replace("%", "%%")
lines = Path(template).read_text().splitlines()
Path(destination).write_text("\n".join(
    f'Exec="{escaped}"' if line.startswith("Exec=") else line for line in lines
) + "\n")
PY
sed 's|^ExecStart=.*|ExecStart=%h/.local/bin/hopscot daemon|' "$unit_source" > "$version/hopscot.service"

# Prepare and verify the new payload before interrupting installed sharing.
stop_installed hopscot-ui TERM
stop_installed hopscot INT
install -Dm644 "$version/$app_id.svg" "$icon"
ln -s -- "${version##*/}" "$version/next"
mv -Tf -- "$version/next" "$app/current"
for executable in hopscot hopscot-ui; do
    ln -s -- "$app/current/$executable" "$version/link"
    mv -Tf -- "$version/link" "$bin/$executable"
done
install -m644 "$version/$app_id.desktop" "$entry"
install -m644 "$version/hopscot.service" "$unit"

if [[ $previous == version.* && $previous != */* && $previous != "${version##*/}" ]]; then
    rm -rf -- "$app/$previous"
fi
if command -v systemctl >/dev/null; then
    systemctl --user daemon-reload 2>/dev/null || true
fi
if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$data/applications"
fi
printf 'Installed Hopscot. Open Hopscot from your app menu.\nCLI: %s/hopscot cli --help\n' "$bin"
