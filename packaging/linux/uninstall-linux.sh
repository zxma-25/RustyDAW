#!/bin/sh
set -eu

install_dir="$HOME/.local/opt/oxide"
applications_dir="$HOME/.local/share/applications"
icons_dir="$HOME/.local/share/icons/hicolor/scalable/apps"

rm -f -- \
    "$install_dir/oxide" \
    "$install_dir/update-linux.sh" \
    "$install_dir/uninstall-linux.sh" \
    "$applications_dir/oxide.desktop" \
    "$icons_dir/oxide.svg"
if [ -d "$install_dir/.update-staging" ]; then
    rm -rf -- "$install_dir/.update-staging"
fi

printf 'Oxide has been uninstalled. Preserved settings: %s/settings.toml\n' "$install_dir"
