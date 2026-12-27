#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
mkdir -p .tools
cd .tools
file=electron-v45.4.1-linux-x64.zip
if [ ! -f "$file" ]; then
  curl --fail --location --retry 2 -o "$file.part" "https://github.com/electron/electron/releases/download/v45.4.1/$file"
  mv "$file.part" "$file"
fi
echo "e1d077c7a087d7e344350ea0c5cd2b7dc5af3d9bf7979474f38e0fc1a560b875 *$file" | sha256sum -c -
unzip -oq "$file" -d electron
