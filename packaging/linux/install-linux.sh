#!/bin/sh
set -eu

version='@VERSION@'
asset="oxide-linux-x86_64.tar.gz"
if [ "$version" = "@VERSION@" ]; then
    version="latest"
    base_url="https://github.com/zxma-25/RustyDAW/releases/latest/download"
else
    base_url="https://github.com/zxma-25/RustyDAW/releases/download/$version"
fi
install_dir="$HOME/.local/opt/oxide"
temporary_dir=$(mktemp -d)
trap 'rm -rf "$temporary_dir"' EXIT HUP INT TERM

printf 'Downloading Oxide %s...\n' "$version"
if command -v curl >/dev/null 2>&1; then
    curl --fail --location --show-error --progress-bar \
        "$base_url/$asset" --output "$temporary_dir/$asset"
elif command -v wget >/dev/null 2>&1; then
    wget "$base_url/$asset" -O "$temporary_dir/$asset"
else
    echo "Install requires curl or wget." >&2
    exit 1
fi

printf 'Installing Oxide into %s...\n' "$install_dir"
mkdir -p "$install_dir"
tar -xzf "$temporary_dir/$asset" -C "$temporary_dir"
install -m 755 "$temporary_dir/oxide" "$install_dir/oxide"
install -m 755 "$temporary_dir/update-linux.sh" "$install_dir/update-linux.sh"
install -m 755 "$temporary_dir/uninstall-linux.sh" "$install_dir/uninstall-linux.sh"
if [ ! -e "$install_dir/settings.toml" ]; then
    install -m 644 "$temporary_dir/settings.toml" "$install_dir/settings.toml"
fi

applications_dir="$HOME/.local/share/applications"
icons_dir="$HOME/.local/share/icons/hicolor/scalable/apps"
mkdir -p "$applications_dir"
mkdir -p "$icons_dir"
install -m 644 "$temporary_dir/oxide.svg" "$icons_dir/oxide.svg"
cat > "$applications_dir/oxide.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Oxide DAW
Comment=Digital audio workstation
Exec=$install_dir/oxide
Path=$install_dir
Icon=$icons_dir/oxide.svg
Terminal=false
Categories=AudioVideo;Audio;
EOF

echo "Oxide $version installed to $install_dir"
echo "Launch it from your applications menu or run: $install_dir/oxide"
