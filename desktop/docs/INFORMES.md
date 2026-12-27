# Visor de tablas extensas

## Uso

Pulsa **Open report** en la barra superior. Elige un archivo local UTF-8 con una de estas estructuras:

- HTML con el bloque de Vydra `<script type="application/json" data-el="data">[...]` o un bloque equivalente con `id="data"`.
- HTML anterior con `const D=` y un objeto de tablas. El selector superior cambia de tabla sin volver a indexar.
- Tabla HTML simple y pequeña, sin scripts, con primera fila de encabezados.
- JSON con una matriz de objetos en la raíz.
- JSONL con un objeto por línea.

La tabla aparece durante la indexación. Una vez completada, **Ctrl+F** activa la búsqueda. Escribe un literal o pulsa Intro para buscar inmediatamente. **Go to row** salta al número de resultado introducido con Intro. La columna **#** conserva el número de fila original, incluso durante la búsqueda. **Columns** permite elegir hasta doce campos y cada fila abre su contenido. La tecla Escape cierra el detalle o el visor. Para probar sin archivo usa **Report** en una tarjeta de demostración. Todas las tarjetas comparten una tabla sintética de 10.000 filas.

## Explorar los datos

- **Charts** calcula las distribuciones en segundo plano para la selección actual. **Group by** elige la columna que define cada grupo. **Row count** cuenta filas. Elegir una medida suma sus valores numéricos no negativos. Revisa las unidades antes de sumar. Los porcentajes de un informe antiguo pueden tener denominadores distintos. Las tablas agregadas pueden incluir totales y subtotales, así que conviene restringir el ámbito antes de interpretar las sumas.
- Hay barras, barras apiladas, diagrama de dos niveles, anillo y tabla ordenada por peso con porcentaje acumulado. Para dos niveles usa **Break down by**. La participación se calcula sobre el total de la medida seleccionada. Una categoría o segmento seleccionable agrega sus condiciones a los filtros de la tabla. Los gráficos muestran hasta ocho grupos y, en dos niveles, hasta ocho subgrupos por rama. La tabla de frecuencias muestra los primeros 100 grupos. El resto se resume sin perder filas en la tabla principal.
- **Filters** combina condiciones mediante «y». Se admiten coincidencia exacta, exclusión, contenido sin distinguir mayúsculas, límites numéricos y datos ausentes. Hay accesos directos para carpeta, archivo o ámbito si existen esas columnas. Las sugerencias son una muestra de la vista y del gráfico, no una lista exhaustiva. Se puede escribir otro valor. Pulsa una etiqueta para quitarla o **Clear all** para reiniciar.
- Pulsa el nombre de columna para alternar entre ascendente, descendente y orden de entrada. Los empates conservan su orden original. Los números se comparan como valores numéricos de doble precisión, el texto en minúsculas y los nulos quedan al final. El clic derecho abre el filtro de ese campo.
- Con **Pages** navegas en bloques de 50 resultados. **Scroll** mantiene el desplazamiento continuo. El detalle abierto muestra campos y estructuras desplegables. **JSON** conserva los números y el texto original. Para registros grandes se ofrece directamente el texto por partes. El informe conserva su archivo de origen intacto.
- **Export** permite CSV o JSONL, con columnas visibles o todas las detectadas. Se exportan todas las filas que coinciden, en el orden activo, aunque estén en otras páginas. El lector toma una instantánea de las posiciones y escribe en un archivo temporal del destino. Solo publica el resultado si el nombre no existía. El CSV antepone una comilla simple a textos que podrían interpretarse como fórmulas. JSONL mantiene los tipos y las estructuras compuestas.
- El tema claro u oscuro se puede cambiar sin salir. Si el documento incluye tiempos de ejecución en el bloque de metadatos, se muestran en la barra de ámbito.

## Diseño

- La interfaz activa se escribe en TypeScript 5.9.3 con comprobación estricta. `frontend/viewer.ts` lleva la tabla, `frontend/queue.ts` la pantalla de tareas y `frontend/shared.ts` el puente con Tauri. El navegador ejecuta el archivo generado `ui/app.js`. Los controles históricos en bench conservan JavaScript.
- El selector GTK entrega el archivo directamente a Rust. El visor lee la tabla como datos y no incorpora HTML al DOM. No se ejecutan scripts del documento. La lectura de filas se detiene al cerrar la matriz. Se consultan hasta 128 KiB del final para localizar tiempos del bloque run, sin desempaquetar los anexos.
- `src/report.rs` localiza las filas en un hilo de fondo, en bloques de 512 KiB. Cada par de posiciones ocupa 16 bytes por fila, más la capacidad reservada por el vector. La memoria del índice crece con la cantidad de filas. El archivo no se duplica en SQLite. Se reconstruye el índice al reabrir.
- La tabla usa filas de altura fija, ocho filas de margen por lado y reutiliza los nodos que siguen visibles. Las lecturas por posición traen 64 vistas previas y se conservan hasta seis páginas. La altura de desplazamiento se comprime para no superar ocho millones de píxeles. El detalle completo se solicita solo bajo demanda.
- La búsqueda recorre el texto JSON serializado en segundo plano. No distingue mayúsculas y minúsculas. Incluye las claves y la sintaxis, y las secuencias escapadas siguen codificadas. Un filtro puede añadir 8 bytes por coincidencia más capacidad de reserva. Cambiar la consulta descarta respuestas anteriores. Hay 180 ms de espera al escribir y consultas de progreso cada 45 ms solo durante indexación o búsqueda.
- El visor es de solo lectura. Admite documentos estables durante la sesión. No edites el archivo abierto. No se guarda el historial de consultas. Los archivos de entrada se cierran al cerrar el visor y terminar las operaciones en curso.

## Alcance

Los gráficos describen campos ya guardados. No se ejecuta el motor, no se recalculan predicciones y no se extraen secuencias FASTA. La vista de dos niveles es configurable. No replica automáticamente la jerarquía científica completa ni todas las reglas especializadas de evidencia, niveles de clasificación o vínculos del HTML. El formato anterior necesita un objeto de matrices JSON con la declaración en los primeros 64 KiB. El lector de HTML estático cubre tablas simples y regulares en archivos de menos de 64 KiB, sin scripts. Para limitar el uso de memoria se restringe cada agrupación a 50.000 categorías y 512 bytes por etiqueta, y la ordenación a 128 MiB de claves de texto. Si se alcanza un límite, reduce la selección o elige otra columna. El selector nativo y la lectura posicional se han implementado para Linux. El bloque HTML debe comenzar en los primeros 4 MiB y cada fila puede ocupar hasta 16 MiB. La selección de columnas toma hasta 256 claves de la primera fila y claves visibles de la vista inicial, de hasta 160 bytes por nombre. Se muestran 160 caracteres por celda como máximo. El detalle conserva el texto JSON y divide registros extensos en fragmentos de 50.000 unidades UTF-16. Una tabla con muchas estructuras anidadas o filas de varios MiB puede tardar más que las muestras.

## Repetir las pruebas

En la raíz del prototipo Linux, con una sesión gráfica disponible:

```sh
./build-ui.sh
cargo test --release --locked
cargo build --release --locked
python bench/e2e.py
python bench/reports.py --out otra-serie.jsonl
python bench/report_summary.py bench/otra-serie.jsonl
```

El comando de medición requiere una ruta de salida nueva dentro de bench. Usa `--sizes 100000 --rounds 1` para una prueba corta. La de un millón de filas incluye una carga completa de control que puede consumir varios GiB. Se ejecutan ventanas reales de Tauri con perfil temporal, WebKitGTK sobre X11 y renderizado por software solicitado. Las muestras se crean en disco fuera del intervalo medido y se eliminan al terminar.

### Qué se mide

La prueba genera tablas HTML de objetos de cinco campos con un objeto anidado y una coincidencia de búsqueda en la última fila. El archivo de 100.000 registros pesa 27,34 MiB y el de 1.000.000 pesa 274,39 MiB. No se utilizan datos del usuario.

- **Carga completa** (eager). Un servidor de pruebas en localhost envía el mismo HTML sintético y un script mínimo que ejecuta JSON.parse sobre todo el bloque y dibuja las primeras 30 filas. Se contabiliza desde el inicio de la navegación hasta dos cuadros de animación tras insertar esas filas. Es un control del patrón de lectura antiguo, no la aplicación original completa.
- **Visor** (windowed). El archivo se abre directamente por ruta de prueba en el proceso de Rust. El cronómetro comienza al invocar Open report, sin interacción con el selector. Se espera hasta que aparecen filas y transcurren dos cuadros. El tiempo de índice mide cuándo la interfaz observa que ha finalizado, nunca antes de la primera medición. También se prueban diez saltos, apertura del último registro, búsqueda sin distinguir mayúsculas, sustitución rápida de consultas y cambio de columnas.
- **Memoria**. La mayor suma de PSS observada en el árbol de procesos de la aplicación, con muestreo aproximado cada 50 ms y cinco muestras adicionales a 100 ms. Incluye la ventana y WebKit. No incluye el servidor de pruebas ni la caché del sistema. El muestreo puede perder picos transitorios.
- **Interpretación**. Las rutas HTTP y de archivo son distintas y las pruebas no incluyen el arranque del proceso ni el tiempo humano de selección. Las cifras comparan las dos estrategias de apertura. No aíslan el efecto de TypeScript, no son una prueba de disco en frío y no predicen el rendimiento de informes con filas mucho más grandes.

### Validación funcional

`cargo test --release --locked` comprueba el almacenamiento y el índice, incluidos saltos entre bloques de lectura, objetos anidados, comillas escapadas, búsqueda sin distinción de mayúsculas, revocación de consultas y entradas mal formadas. `python bench/e2e.py` recorre la vista de tareas y la apertura del ejemplo en la ventana Tauri. `python bench/test_formats.py` abre por ruta de prueba HTML, JSON con BOM y JSONL con CRLF. Cada archivo de esta prueba contiene 5.000 objetos y una fila que cruza el límite de bloque. El selector GTK requiere interacción manual y queda fuera de los ensayos automatizados.

### Resultados de la segunda iteración en Linux

Medianas de tres procesos por variante y tamaño. Datos de bench/report-results.jsonl. La última columna corresponde a la mediana de los máximos observados en cada arranque.

| Filas | Estrategia | Primera vista | Índice listo | Salto | Búsqueda | PSS máxima observada |
|---:|---|---:|---:|---:|---:|---:|
| 100.000 | Carga completa | 410 ms | — | — | — | 468,17 MiB |
| 100.000 | Visor | 192 ms | 192 ms | 49,0 ms | 89 ms | 305,06 MiB |
| 1.000.000 | Carga completa | 26071 ms | — | — | — | 1315,23 MiB |
| 1.000.000 | Visor | 199 ms | 392 ms | 55,0 ms | 145 ms | 322,68 MiB |

En el archivo de 274,39 MiB se observa un 75,5 % menos de PSS máxima con el visor. La primera vista permaneció por debajo de 210 ms en las tres repeticiones con un millón de filas. La búsqueda se midió enviando la consulta con Intro. El salto se resume mediante la mediana de las medianas de diez posiciones por proceso. Al volver al inicio tras cambiar columnas se contaron 25 filas en el DOM en esta ventana de 1220 × 870. El número varía con la altura disponible.

## Tercera iteración · Pruebas de integración

Se ejecutaron tres rondas por cada informe local en WebKitGTK en Linux x86-64. El entorno gráfico de prueba usa X11 y solicita renderizado por software. Se limitaron las compilaciones a dos trabajos y se usó prioridad baja. Otros procesos pueden influir en los tiempos.

Cada apertura comenzó en un perfil temporal nuevo. Las ventanas llegaron hasta la última fila de la tabla más larga. Se recorrieron las tablas disponibles, se activaron cinco vistas gráficas y se comprobó que al pulsar una categoría coincidiera la cantidad de filas. Se comprobó el cambio de sentido de la ordenación, un filtro numérico, la paginación si había más de 50 filas y el detalle del último registro. El filtro numérico de la prueba conserva todos los valores para comparar las cantidades exportadas en CSV y JSONL con las de la tabla completa. Una prueba unitaria independiente comprueba la exclusión de filas, el orden del CSV y la cantidad de líneas del JSONL.

Los archivos de exportación se crearon en directorios temporales y se eliminaron al terminar. Se comparó el SHA-256 de cada HTML antes y después de cada recorrido y se validó el número de filas de cada tabla con una lectura independiente en Python. El registro solo guarda tamaños, tiempos y recuentos. No contiene valores de las celdas. Las rutas de prueba omiten los diálogos nativos de apertura y guardado.

### Medianas de los seis archivos

| Bytes | Tablas | Filas totales | Filas de prueba | Vista (ms) | Índice (ms) | Gráfico (ms) | Orden (ms) | PSS (MiB) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 3.700 | 1 | 8 | 8 | 218 | 218 | 83 | 76 | 273,14 |
| 86.526 | 1 | 12 | 12 | 193 | 193 | 76 | 67 | 270,2 |
| 220.194 | 4 | 818 | 506 | 201 | 201 | 82 | 93 | 283,03 |
| 363.114 | 4 | 1.360 | 756 | 211 | 211 | 76 | 79 | 283,81 |
| 8.636.091 | 4 | 41.243 | 16.656 | 223 | 224 | 76 | 75 | 288,92 |
| 49.941.737 | 4 | 180.915 | 119.071 | 200 | 259 | 210 | 176 | 299,92 |

Las cifras de filas totales suman las tablas del archivo. No equivalen a entidades únicas. La primera vista se mide desde la orden de abrir hasta dos cuadros después de la inserción de filas. El tiempo de índice corresponde al momento en que el visor observa la finalización, como mínimo el de la primera vista. El gráfico mide el primer cálculo de barras y el orden mide la primera ordenación numérica ascendente, ambos sobre la tabla elegida para la prueba. La PSS es la mediana de los picos muestreados durante la sesión completa, aproximadamente cada 70 ms. El muestreo puede perder máximos breves. No hay un control que ejecute los scripts originales de los HTML reales.

### Regresión con archivos sintéticos

El mismo recorrido de salto, detalle, búsqueda y columnas de la segunda iteración se repitió tres veces por tamaño con el visor actualizado. Las columnas son filas, variante, repeticiones, MiB de archivo, primera vista, índice listo, salto y búsqueda en ms, pico PSS en MiB y filas finales en el DOM.

```text
rows mode launches mib first_ms full_ms median_jump_ms search_ms peak_sample_mib rows_dom
100000 windowed 3 27.34 182 182 48.0 93 278.68 25
1000000 windowed 3 274.39 184 368 49.5 115 291.93 25
```

### Reproducción

```sh
python bench/real_reports.py --results ../Vydra/results --rounds 3 --out repeticion-real.jsonl
python bench/real_summary.py bench/repeticion-real.jsonl
python bench/reports.py --only-viewer --rounds 3 --out repeticion-visor.jsonl
python bench/report_summary.py bench/repeticion-visor.jsonl
```

Los archivos de resultados se crean con nombre nuevo. La prueba real está adaptada a los seis informes de esta colección, sus formatos y el nombre informe.html. Las series archivadas son bench/real-series.jsonl y bench/viewer-v3.jsonl.
