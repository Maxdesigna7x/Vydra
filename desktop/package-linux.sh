#!/bin/sh
# Package the tested Linux release and its system-WebKit launcher.
set -eu
cd "$(dirname "$0")"
mkdir -p dist/Vydra-Lab
cp target/release/vydra-lab dist/Vydra-Lab/vydra-lab
sed 's|./target/release/vydra-lab|./vydra-lab|' vydra-lab >dist/Vydra-Lab/abrir.sh
chmod +x dist/Vydra-Lab/abrir.sh
cp docs/INFORMES.md dist/Vydra-Lab/
cat >dist/Vydra-Lab/LEEME.txt <<'TXT'
Vydra Lab · Visor de tablas y simulador · Linux x86-64
Ejecuta ./abrir.sh en un escritorio con GTK3, WebKitGTK 4.1 y SQLite compatibles con Arch Linux.
Open report abre archivos HTML de Vydra, JSON o JSONL de solo lectura. Ctrl+F busca en el JSON serializado y Go to row salta a un resultado al pulsar Intro. Columns cambia los campos visibles. Pulsa en una fila para consultar el detalle.
Charts abre los gráficos. Filters añade filtros. Pulsa en el encabezado para ordenar y en Export para guardar CSV o JSONL en un archivo nuevo.
Report en las tarjetas de ejemplo abre una tabla simulada. El simulador no ejecuta análisis.
Consulta INFORMES.md para conocer las mediciones. Los scripts y datos de las pruebas están en el proyecto fuente.
TXT
tar -C dist -czf dist/Vydra-Lab-linux-x86_64.tar.gz Vydra-Lab
sha256sum dist/Vydra-Lab-linux-x86_64.tar.gz
