# Plan del prototipo

## Tercera iteración · Informes y tablas existentes

La implementación permanece en Vydra-tauri. El motor y los informes existentes se usan únicamente como referencia de formato o entradas en modo lectura. No hay cambios en los otros proyectos. El lector en src/report/legacy.rs separa las tablas de HTML antiguo. src/report/tools.rs procesa filtros, orden, agregaciones y exportación en hilos de trabajo. frontend/explore.ts enlaza los controles, gráficos y selección. La navegación se mantiene en frontend/viewer.ts.

La validación cubre las tablas detectadas en seis archivos locales, el comportamiento del visor en WebKitGTK y la conservación de los archivos de entrada. Consulta [INFORMES.md](INFORMES.md) para ver el alcance y las diferencias con el informe científico original.

## Segunda iteración · TypeScript y lectura de informes

El visor de tablas y la interfaz activa se implementaron en TypeScript estricto. **Open report** usa un selector real en Linux y lectura de archivos en Rust. Los selectores de las tareas simuladas siguen siendo virtuales. Consulta [arquitectura, límites y pruebas del visor](INFORMES.md). La carpeta bench/paged preserva el control de la primera iteración.

## Primera iteración · Ventana y cola

Objetivo: separar el coste del contenedor de escritorio y el del historial manteniendo los componentes visuales de Vydra.

1. Congelar la interfaz y el icono de [Vydra 0.3.9](https://github.com/Maxdesigna7x/Vydra/tree/22ba3514a4e041b741a78097004af3871e11a215) en bench/original. No modificar los repositorios existentes.
2. Comparar Electron y Tauri con esa misma pantalla, datos y servicio de prueba.
3. En la variante autónoma usar IPC local, SQLite, paginación y notificaciones de cambios. Mantener los diálogos, temas y tarjetas.
4. Probar cancelación, persistencia, navegación y respuesta con un historial grande. Publicar resultados crudos junto a la metodología.
5. Decidir según los datos si compensa mantener otro contenedor. Dejar instaladores, firma, actualizaciones y validación multiplataforma para una fase posterior.

## Qué se implementó

El ejecutable empaqueta los archivos de ui. No inicia un servidor en el uso normal. La única URL HTTP de la ventana principal se usa en el ensayo controlado, en 127.0.0.1 y el puerto efímero de la prueba. El adaptador ui/lab.js traduce las acciones de la interfaz a comandos de Rust. src/store.rs conserva los estados y valida las transiciones. src/main.rs gestiona la ventana, las peticiones y un hilo que duerme cuando no hay tareas.

El modo normal guarda la base en el directorio de datos de com.vydra.desktop.lab (por defecto ~/.local/share/com.vydra.desktop.lab/simulation.sqlite en Linux). Los tres ejemplos iniciales permiten explorar sin configurar la instalación. Los nombres que se introducen en los campos se almacenan como texto. El selector de carpetas es virtual. La simulación avanza durante doce pasos de un segundo. Al reabrir, las tareas que estaban en curso quedan interrumpidas con su progreso y se pueden reanudar. Las tareas en espera se conservan. Un bloqueo de archivo limita el uso a una instancia interactiva por perfil.

### Prueba manual

1. Abre la aplicación, cambia el tema y prueba el filtro con “Task 2”.
2. Pulsa **New task**. Deja las etiquetas de ejemplo, revisa **Advanced options** y pulsa **Start task**.
3. Abre los detalles y el registro. Cancela, reanuda y deja terminar la tarea.
4. Abre **Report** para abrir la tabla de simulación. Cierra y vuelve a abrir para verificar la persistencia.
5. Para comprobar el ensayo automatizado usa las instrucciones de [mediciones](MEDICIONES.md).

## Límites y criterio de decisión

El prototipo cubre el contenedor y la gestión visual de tareas. Las opciones del motor están deshabilitadas. No ejecuta inferencia, no genera los informes científicos de la aplicación completa, no instala dependencias del motor ni se conecta a la instalación existente. Los textos de la FAQ original describen el producto completo. Una tarea completada en Lab indica que terminó el temporizador.

El historial limita el número de tarjetas que se transfieren a la vista. La búsqueda por subcadena y la ordenación todavía pueden recorrer la tabla. La numeración de pendientes es relativa a la página. Para una aplicación distribuible quedan por resolver el aviso gráfico de segunda instancia, la recuperación de errores de disco y las pruebas de accesibilidad, HiDPI y controladores gráficos. Mantener Electron disponible mientras se contrasta el comportamiento con aceleración gráfica y en Windows.
