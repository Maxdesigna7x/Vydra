# Medición de escritorio en Linux

## Cómo repetir

En una sesión gráfica Linux x86-64 con X11 o XWayland, desde la raíz del prototipo:

```sh
./bench/prepare.sh
cargo test --release --locked
python bench/e2e.py
python bench/run.py --out nueva.jsonl
python bench/summary.py bench/nueva.jsonl
```

Se necesita Python 3, curl y unzip además de las dependencias de compilación del README. El primer script descarga Electron 45.4.1 desde su release oficial y verifica el SHA-256 antes de extraerlo en .tools. El nombre de salida se resuelve dentro de bench y debe estar libre. No se requieren npm, modelos ni una instalación de Vydra. Cada ronda abre ventanas visibles y después las cierra. Evita cambiar el foco o iniciar otras aplicaciones durante la prueba.

## Controles

- **electron** y **tauri** cargan los mismos HTML, CSS, icono y JavaScript congelados en bench/original. El servidor HTTP de prueba devuelve una lista sintética precalculada. Se conserva el sondeo de 1500 ms. La ventana Electron usa la versión de Desktop 0.3.9 con un lanzador de prueba mínimo, sin el instalador, el preload de navegación ni el proceso científico. Tauri abre la misma URL local en WebKitGTK.
- **native** es el prototipo Tauri con HTML integrado, IPC de Rust, notificaciones y páginas de 50 filas. El nombre identifica el backend nativo. La vista sigue siendo web. El ensayo incluye crear y poblar SQLite en memoria al arrancar. La aplicación normal persiste en disco. Esta variante combina varios cambios, por lo que la diferencia no se puede atribuir únicamente al lenguaje.
- La prueba usa un perfil temporal nuevo por lanzamiento, 1220 × 870, X11, LIBGL_ALWAYS_SOFTWARE=1, --disable-gpu en Electron y WEBKIT_DISABLE_DMABUF_RENDERER=1 en WebKit. Esta última opción evita los errores de creación de búfer GBM observados aquí. Los controles solicitan renderizado por software sin garantizar rutas gráficas idénticas. Se conserva la caché del sistema operativo.
- Tiempo de interacción desde antes de crear el proceso hasta recibir una señal tras cargar las tarjetas, esperar dos cuadros, abrir detalles, esperar otros dos cuadros y probar los diálogos de tarea y FAQ. Incluye el canal de confirmación HTTP o IPC. El tiempo de detalles mide desde el clic hasta dos requestAnimationFrame, una aproximación que depende del refresco.
- Tras esperar 1 s se lee /proc cada 500 ms durante 4 s. La memoria es la suma de PSS de la ventana y sus descendientes. Las páginas compartidas cuentan proporcionalmente. La CPU es el incremento de tiempo de usuario y sistema dividido por tiempo de pared, 100 % equivale a un núcleo. No se incluyen el controlador Python, servidor de prueba, compositor del sistema ni VRAM. Los procesos muy breves entre muestras pueden quedar fuera.
- Se rota el orden de las tres variantes. Se informa la mediana de tres arranques por combinación. La PSS de cada arranque también es la mediana de sus nueve lecturas. Una ventana de observación corta y tres rondas no permiten estimar percentiles de cola, consumo energético ni estabilidad durante horas.

## Entorno

Arch Linux x86-64, Intel Core i3-12100, 8 hilos, 31 GiB de RAM visibles, WebKitGTK 2.54.5, Rust 1.100.1, compilación release. El binario Tauri enlaza bibliotecas del sistema. El directorio extraído de Electron ocupa 274 MiB e incluye Chromium. Comparar esos tamaños directamente no mide el espacio total instalado.

## Resultados

[18 observaciones originales](../bench/samples.jsonl) · [Cálculo de medianas](../bench/summary.py). En esa primera serie la espera previa fue de un segundo. El campo warmup se añadió para la segunda serie.

| Historial | Variante | Tarjetas | Interacción (ms) | Detalles (ms) | PSS (MiB) | CPU inicial (%) | Procesos |
|---:|---|---:|---:|---:|---:|---:|---:|
| 10 | Electron | 10 | 233,25 | 13,1 | 309,12 | 0,98 | 8 |
| 10 | Tauri, misma vista | 10 | 396,85 | 64 | 278,43 | 9,79 | 3 |
| 10 | Tauri + SQLite | 10 | 326,88 | 48 | 284,21 | 10,02 | 3 |
| 1.000 | Electron | 1.000 | 485,16 | 62 | 385,16 | 4,63 | 8 |
| 1.000 | Tauri, misma vista | 1.000 | 573,26 | 129 | 345,47 | 28,35 | 3 |
| 1.000 | Tauri + SQLite | 50 | 337,63 | 48 | 293,69 | 7,83 | 3 |

### Lectura

Al cambiar solo el contenedor y mantener 1.000 tarjetas, Tauri ahorra 39,69 MiB y tarda 88,10 ms más. Con la variante paginada se ahorran 91,47 MiB (23,7 %) y 147,53 ms (30,4 %) frente a Electron. Con 10 tarjetas el prototipo tarda 93,63 ms más y ahorra 24,91 MiB.

La CPU inicial es inestable. Por ejemplo, la variante paginada con 1.000 filas osciló entre 4,66 % y 60,41 % de un núcleo. No extrapolar la mediana al uso sostenido.

**Recomendación.** Conservar la paginación y los eventos. El control adicional de abajo compara las dos ventanas con esas mejoras. Antes de retirar Electron, ensayar sesiones largas en equipos objetivo. Las cifras corresponden al escritorio con datos de demostración. No miden el arranque del entorno científico, la inferencia, el consumo GPU ni el ciclo completo del producto.

## Controles adicionales

Para reproducir las dos series complementarias con nombres de archivo nuevos:

```sh
python bench/run.py --sizes 1000 --rounds 1 --warmup 5 --seconds 12 --out reposo.jsonl
python bench/summary.py bench/reposo.jsonl
python bench/run.py --apps electron-page tauri-page --sizes 1000 --out paginacion.jsonl
python bench/summary.py bench/paginacion.jsonl
```

El control de paginación usa la versión de la interfaz de Lab en ambos contenedores. El servidor local devuelve la primera página de 50 registros del conjunto de 1.000. El adaptador de lectura se reemplaza al servir el JavaScript, sin tocar los archivos de referencia. No hay sondeo periódico. Se mide el coste de presentar la página con los dos motores web, sin incluir la generación de los datos en Rust.

La serie inicial se hizo antes de añadir el bloqueo de archivo del perfil normal, el indicador de avance de tareas simuladas y la prueba de integración opcional. Las muestras no contienen tareas activas y el perfil de prueba usa SQLite en memoria. Las series complementarias usan el binario final.

### CPU después del arranque

[Una observación por variante](../bench/idle.jsonl), con 1.000 tareas, 5 s previos de espera y 12 s de muestreo. Electron con la interfaz original registró 3,33 % de un núcleo y 387,66 MiB. Tauri con esa misma vista registró 19,24 % y 344,64 MiB. El prototipo paginado con SQLite registró 0,16 % y 289,08 MiB. Es una comprobación puntual con la ventana visible. Las cifras incluyen las renovaciones del historial en las variantes que lo consultan periódicamente.

### Ambos contenedores con la misma paginación

[Seis observaciones](../bench/pages.jsonl). Medianas de tres lanzamientos por variante, 1.000 registros disponibles y 50 tarjetas visibles, 1 s de estabilización y 4 s de muestreo.

| Variante | Interacción (ms) | Detalles (ms) | PSS (MiB) | CPU inicial (%) |
|---|---:|---:|---:|---:|
| Electron paginado | 209,23 | 21,8 | 310,43 | 0,00 |
| Tauri paginado | 362,62 | 65 | 288,50 | 10,77 |

La CPU observada como 0,00 % está por debajo de la resolución de la medición. Tauri ahorra 21,93 MiB (7,1 %) a igualdad de interfaz paginada y tarda 153,39 ms más en completar el recorrido. Las rondas de este control se hicieron después de la primera serie. Las diferencias entre series también pueden reflejar el estado del equipo.

**Decisión recomendada.** Priorizar paginación y eliminar el sondeo en reposo en la interfaz compartida. Si la prioridad es la velocidad de apertura en este equipo, mantener Electron. Si la prioridad es reducir memoria o distribuir un ejecutable pequeño en sistemas con WebKitGTK instalado, seguir evaluando Tauri.
