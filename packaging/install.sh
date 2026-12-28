#!/bin/sh
# Puts the icon and the menu entry where a Linux desktop looks for them, for
# the current user. Wayland shows a program's taskbar icon from this entry
# (named by the window's app id), not from the window. The launcher and the
# game share the app id `melon`, so this one entry gives both their icon. The
# client's own packaging/install.sh writes the same entry, but starts the game
# directly: the one run last stays.
# Usage: packaging/install.sh [path of the melon-launcher binary]
set -e
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
# Without a path: a plain release build's, else a `--target` build's for
# this machine's CPU (`target/aarch64-unknown-linux-gnu/release`).
bin=$1
if [ -z "$bin" ]; then
    bin=$root/target/release/melon-launcher
    cross=$root/target/$(uname -m)-unknown-linux-gnu/release/melon-launcher
    [ -x "$bin" ] || [ ! -x "$cross" ] || bin=$cross
fi
if [ ! -x "$bin" ]; then
    echo "No launcher at $bin: build it (cargo build --release) or name its path" >&2
    exit 1
fi
bin=$(realpath "$bin")
data=${XDG_DATA_HOME:-$HOME/.local/share}
mkdir -p "$data/applications"
for size in 48 128 256; do
    dir="$data/icons/hicolor/${size}x${size}/apps"
    mkdir -p "$dir"
    cp "$here/melon$([ $size = 256 ] || echo "-$size").png" "$dir/melon-face.png"
done
# Quoted, as the path may hold spaces.
while IFS= read -r line; do
    case $line in
        Exec=*) printf 'Exec="%s"\n' "$bin" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$here/melon.desktop" > "$data/applications/melon.desktop"
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -f -q "$data/icons/hicolor" 2>/dev/null || true
echo "Installed: $data/applications/melon.desktop"
