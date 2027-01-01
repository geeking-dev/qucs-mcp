#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Crea el paquete instalable a partir de los ejecutables de cada sistema.
#   tools/package.sh CARPETA     con CARPETA/linux-x64/qucs-mcp, CARPETA/windows-x64/qucs-mcp.exe...
# Sin argumento usa solo el ejecutable de Linux x64 que haya compilado cargo, para probar.
set -euo pipefail
input=${1:+$(realpath "$1")}
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
grep -q "\"version\": \"$version\"" plugin.json || { echo "plugin.json y Cargo.toml tienen versiones distintas" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/qucs-mcp"
mkdir "$root"
if [ -n "$input" ]; then
    cp -r "$input"/. "$root"
else
    mkdir "$root/linux-x64"
    cp target/release/qucs-mcp "$root/linux-x64/"
fi
cp plugin.json LICENSE "$root"
python3 tools/licenses.py > "$root/THIRD-PARTY.txt"
find "$root" -type d -exec chmod 755 {} +
find "$root" -type f -exec chmod 644 {} +
find "$root" -type f \( -name qucs-mcp -o -name qucs-mcp.exe \) -exec chmod 755 {} +
mkdir -p dist
out="dist/qucs-mcp-$version.tar.gz"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$work" -cf - qucs-mcp | gzip -9n > "$out"
ls -l "$out"
