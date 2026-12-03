#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: update-linux.sh PID TARGET STAGED_BINARY" >&2
    exit 2
fi

pid=$1
target=$2
staged=$3
expected="$HOME/.local/opt/oxide/oxide"

if [ "$target" != "$expected" ] || [ ! -f "$staged" ]; then
    echo "Refusing to update outside the managed Oxide installation." >&2
    exit 1
fi

while kill -0 "$pid" 2>/dev/null; do
    sleep 0.25
done

next="$target.new"
backup="$target.backup"
cp -- "$staged" "$next"
chmod 755 "$next"
mv -- "$target" "$backup"
if mv -- "$next" "$target"; then
    rm -f -- "$backup" "$staged"
else
    mv -- "$backup" "$target"
    rm -f -- "$next"
    echo "Could not install update; restored the previous Oxide version." >&2
    exit 1
fi

exec "$target"
