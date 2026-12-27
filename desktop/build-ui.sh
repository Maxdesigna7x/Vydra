#!/bin/sh
set -eu
cd "$(dirname "$0")"
mkdir -p .tools/ts
if [ ! -f .tools/typescript.tgz ]; then
  curl -fsSL --retry 2 'https://registry.npmjs.org/typescript/-/typescript-5.9.3.tgz' -o .tools/typescript.tgz.part
  mv .tools/typescript.tgz.part .tools/typescript.tgz
fi
echo '10e108c9cf7d5f2879053dff18515fb405abf2ccef63eaaf017d9c571687a1d3  .tools/typescript.tgz' | sha256sum -c -
tar xzf .tools/typescript.tgz -C .tools/ts --strip-components=1
node .tools/ts/bin/tsc -p tsconfig.json
node --check ui/app.js
