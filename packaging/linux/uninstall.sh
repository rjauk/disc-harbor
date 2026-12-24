#!/usr/bin/env bash
# Removes Disc Harbor. Your music is never touched; your settings and the
# saved list of your music stay in ~/.config/DiscHarbor unless you say so.
set -euo pipefail
# The atracdenc encoder goes too, if Disc Harbor put it there.
if [ -f "$HOME/.local/bin/.atracdenc-from-disc-harbor" ]; then
    rm -f "$HOME/.local/bin/atracdenc" "$HOME/.local/bin/.atracdenc-from-disc-harbor"
fi
rm -f "$HOME/.local/bin/disc-harbor" \
      "$HOME/.local/bin/disc-harbor-himd" \
      "$HOME/.local/share/applications/disc-harbor.desktop" \
      "$HOME/.local/share/icons/hicolor/256x256/apps/disc-harbor.png"
update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
echo "Disc Harbor has been removed."

read -r -p "Also forget your settings and the saved list of your music? [y/N] " answer
case "${answer:-n}" in
    [Yy]*) rm -rf "$HOME/.config/DiscHarbor" "$HOME/.local/share/DiscHarbor"; echo "Forgotten." ;;
esac

rules=/etc/udev/rules.d/60-disc-harbor.rules
if [ -f "$rules" ]; then
    read -r -p "Also remove the USB permission rule for MiniDisc recorders (needs your password)? [y/N] " answer
    case "${answer:-n}" in
        [Yy]*) sudo rm -f "$rules"; sudo udevadm control --reload-rules; echo "Removed." ;;
    esac
fi
