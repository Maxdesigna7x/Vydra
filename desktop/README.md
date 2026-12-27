# Vydra Lab · Tauri 2
Prototipo independiente de escritorio. Usa la interfaz de Vydra Desktop 0.3.9 y tareas simuladas. Incluye un visor de tablas HTML, JSON y JSONL de solo lectura. No ejecuta inferencia.

[Visor de informes extensos y rendimiento](docs/INFORMES.md) · [Plan, arquitectura y estado](docs/PLAN.md) · [Mediciones y límites](docs/MEDICIONES.md)

Desde esta carpeta en Linux ejecuta `./vydra-lab`. Para compilar, usa `cargo build --release --locked` y abre `target/release/vydra-lab`. Requiere Rust, pkg-config, SQLite, GTK 3 y WebKitGTK 4.1 con sus archivos de desarrollo para compilar.

La comparación se lanza con `python bench/run.py`. Consulta los requisitos y los controles en el documento de mediciones.

## Informes reales

[Guía del visor, pruebas con archivos reales y límites](docs/INFORMES.md) · [Mediciones individuales](bench/real-series.jsonl)

**Open report** acepta informes recientes, los antiguos de cuatro tablas, tablas estáticas sencillas y datos JSON o JSONL. Cambia de tabla con el selector de la barra superior. **Charts** abre los gráficos bajo demanda. Cada encabezado alterna orden ascendente, descendente y original. Usa clic derecho para filtrar esa columna. **Export** guarda en un archivo nuevo todas las filas de la selección en CSV o JSONL. Las tarjetas de demostración siguen abriendo datos sintéticos.

## Leer un informe

Abre **Open report** y selecciona el archivo. El visor muestra la primera ventana de filas mientras Rust crea el índice. Usa **Ctrl+F**, **Go to row**, **Columns** y haz clic en una fila para abrir su detalle. **Report** en las tareas de ejemplo abre una tabla sintética.

La interfaz activa se ha migrado a TypeScript estricto. Edita los archivos de frontend y ejecuta `./build-ui.sh && cargo build --release --locked`. El script requiere Node, curl y tar. Verifica la descarga de TypeScript 5.9.3. El JavaScript ya compilado se incluye en ui para que no haga falta Node al usar el binario.

## Uso rápido

- Abre **New task** y pulsa **Start task** con los nombres de ejemplo. El simulador recorre doce pasos y permite cancelar y reanudar.
- La lista se filtra por nombre y destino. **Browse** solo muestra rutas virtuales.
- Para ejecutar las pruebas, usa `cargo test --release --locked` y `python bench/e2e.py` después de compilar el ejecutable.
- El entorno probado es Linux x86-64 con sesión gráfica. Para preparar la comparación en otro equipo, `./bench/prepare.sh` descarga Electron 45.4.1 y comprueba su suma de verificación. La prueba usa ventanas reales.
- El lanzador selecciona el modo de compatibilidad de WebKitGTK para este equipo. No requiere acceso al proyecto original.

La interfaz base y el icono proceden de [Maxdesigna7x/Vydra, commit 22ba351](https://github.com/Maxdesigna7x/Vydra/tree/22ba3514a4e041b741a78097004af3871e11a215). La carpeta bench/original conserva los archivos de referencia. Los estilos del prototipo están en ui y el código de la interfaz en frontend. El nombre interno native de los ensayos identifica Tauri con backend Rust, que sigue usando WebView.

## Entregables de esta ejecución

- [Paquete de prueba Linux x86-64](dist/Vydra-Lab-linux-x86_64.tar.gz). Descomprime y ejecuta `./Vydra-Lab/abrir.sh`. Incluye el binario release y el lanzador de compatibilidad. Necesita las bibliotecas dinámicas del sistema.
- [Serie principal](bench/samples.jsonl), [observación prolongada](bench/idle.jsonl) y [control de paginación](bench/pages.jsonl).
- [Validación de Rust y WebKit](docs/VALIDACION.txt).

## Segunda serie de rendimiento

[Resultados del visor](docs/INFORMES.md) · [Datos por ejecución](bench/report-results.jsonl) · [Prueba reproducible](bench/reports.py)

`python bench/report_summary.py` resume la serie guardada. Para preparar otro paquete después de compilar la versión release, ejecuta `./package-linux.sh`. La distribución usa bibliotecas compartidas del sistema.
