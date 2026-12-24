#!/usr/bin/env bash
# Installs Disc Harbor for you (no administrator password needed), adds it
# to the applications menu and, if you agree, lets it use MiniDisc
# recorders over USB (that part asks for your password once).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
bin="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor/256x256/apps"
mkdir -p "$bin" "$apps" "$icons"

install -m 755 "$here/disc-harbor" "$bin/disc-harbor"
# The Hi-MD writer: a separate program Disc Harbor runs, kept next to it.
if [ -f "$here/disc-harbor-himd" ]; then
    install -m 755 "$here/disc-harbor-himd" "$bin/disc-harbor-himd"
fi
# The atracdenc encoder for LP2, LP4 and ATRAC3plus (kept next to Disc
# Harbor, where it looks first). An atracdenc you installed yourself stays.
if [ -f "$here/atracdenc" ]; then
    if [ ! -e "$bin/atracdenc" ] || [ -f "$bin/.atracdenc-from-disc-harbor" ]; then
        install -m 755 "$here/atracdenc" "$bin/atracdenc"
        touch "$bin/.atracdenc-from-disc-harbor"
    else
        echo "Keeping the atracdenc already in $bin."
    fi
fi
install -m 644 "$here/disc-harbor.png" "$icons/disc-harbor.png"
# The menu entry points at the program itself, in case ~/.local/bin isn't on the PATH.
sed "s|^Exec=.*|Exec=$bin/disc-harbor|" "$here/disc-harbor.desktop" > "$apps/disc-harbor.desktop"
update-desktop-database "$apps" >/dev/null 2>&1 || true
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
echo "Disc Harbor is installed: find it in your applications menu, or run $bin/disc-harbor"

rules=/etc/udev/rules.d/60-disc-harbor.rules
if [ -f "$rules" ] && cmp -s "$here/60-disc-harbor.rules" "$rules"; then
    echo "MiniDisc recorders can already be used over USB."
    exit 0
fi
echo
echo "To use a MiniDisc recorder over USB, Linux needs a small permission rule"
echo "(copied to $rules). This needs your password once."
read -r -p "Add it now? [Y/n] " answer
case "${answer:-y}" in
    [Yy]*)
        sudo install -m 644 "$here/60-disc-harbor.rules" "$rules"
        sudo udevadm control --reload-rules
        sudo udevadm trigger --subsystem-match=usb --subsystem-match=block
        echo "Done. Unplug the recorder and plug it in again if it's connected."
        ;;
    *)
        echo "Skipped. Run this script again to add it later."
        ;;
esac
