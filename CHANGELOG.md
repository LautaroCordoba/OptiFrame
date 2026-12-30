# Registro de cambios

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el
proyecto usa [SemVer](https://semver.org/lang/es/).

## [0.1.2] - 2026-12-30

### Agregado

- En Configuración podés marcar programas para que se cierren al tocar **Abrir Fortnite**.

## [0.1.1] - 2026-12-29

### Más rápido

- El historial se lee repartido entre los núcleos y cada sesión se calcula una sola vez.
- La cantidad de módulos de RAM se lee de la tabla SMBIOS, sin abrir PowerShell.
- La ventana ya no mide dos veces seguidas los programas en segundo plano.

### Cambiado de nombre

- El programa pasa a llamarse **OptiFrame · Optimizador para Fortnite** (antes BroukenFPS).
  Los ejecutables son `optiframe.exe` y `optiframe-cli.exe`. Para conservar el historial y la
  configuración, poné el nuevo en la misma carpeta que el anterior.

### Corregido

- La tarea de recuperación quedaba creada después de cerrar una sesión con normalidad.
- Abrir el programa con otra copia ya abierta deshacía la sesión activa. Ahora solo puede
  haber una.
- Una sesión nueva podía pisar los valores originales que habían quedado sin restaurar. Ahora
  no empieza hasta restaurarlos.
- Seguridad: las herramientas de Windows se llaman con su ruta completa, las DLL se cargan solo
  desde System32 y la herramienta de NVIDIA se extrae en Archivos de programa y se compara
  entera antes de usarla.
- Con otra cuenta de administrador ya no se escribe la preferencia de GPU en la cuenta
  equivocada.

### Cambiado

- La tarea de recuperación al iniciar sesión de Windows es automática mientras hay una sesión y
  ejecuta una copia en Archivos de programa. Se quitó la opción de la consola.
- La ventana ya no muestra vista previa en ningún hardware.

## [0.1.0] - 2026-12-29

### Agregado (rediseño "Foco" y tester de FPS)

- Interfaz "Foco": barra superior con Sesión, Diagnóstico, Historial y Configuración, manos
  ASCII, botón principal **Abrir Fortnite** y lista de optimizaciones en un panel lateral.
- Medidor de FPS propio por ETW (`core/src/etw.rs`), pasivo y sin dependencias externas.
- Medición automática de cada sesión de juego, con separación de lobby y partida a partir
  del log del juego (`core/src/partida.rs`, solo lectura y en la lista blanca).
- Historial de sesiones en CSV (`core/src/historial.rs`) y comparación automática con y sin
  optimización, con el botón "Jugar sin optimizar" para generar la base.
- `broukenfps-cli.exe --fps [proceso] [segundos]`.
- Resolución 3D fija calculada según la PC (gama, video, núcleos, memoria) y los Hz del monitor,
  que nunca sube la que ya tenés; resolución dinámica apagada; NVIDIA Reflex en On sin Boost.
- Límite de FPS propuesto a partir de tus sesiones medidas (95 % del promedio en partida, entre
  60 y el doble de los Hz), solo con 3 o más sesiones y sin pisar uno puesto por vos.
- Nueva optimización: Fortnite usa la GPU de alto rendimiento en la configuración de gráficos
  de Windows (preferencia por aplicación, solo en tu usuario). Se aplica al abrir el juego y se
  revierte al cerrar la sesión; con una sola GPU no cambia nada.
- Diagnóstico avisa si la planificación de GPU acelerada por hardware está apagada (activarla
  exige reiniciar, así que el programa no la cambia).
- Cada sesión del historial anota los parámetros de lanzamiento del launcher de Epic y avisa
  cuando dos sesiones comparadas difieren en eso.
- **Abrir Fortnite** cierra el juego y el launcher de Epic si están abiertos y los abre de cero.

### Cambiado

- El módulo de NVIDIA usa la herramienta oficial NVIDIA Profile Inspector, incluida en el programa:
  parte del perfil de Fortnite que ya trae el driver, cambia ocho ajustes verificados (modo de
  energía, filtrado de texturas, V-Sync, Low Latency en On —que coincide con Reflex en On del
  .ini— y los valores del pack Potato Graphics), comprueba que quedaron y restaura sus valores.
- El .ini del juego queda siempre en solo lectura durante la sesión y vuelve a su estado y
  valores originales al terminar.
- Se aplica directo, sin vista previa, con hardware y perfil validados.
- La comparación A/B de la interfaz pasa a ser automática; la guiada sigue en la consola.

### Licencia

- El proyecto es propietario (todos los derechos reservados).

### Eliminado

- PresentMon y su archivo de argumentos: lo reemplaza el medidor propio.
- Las pantallas de Comparar, Avisos, Backups y Plan, y el menú "Más".

### Agregado (anterior)

- Fase 1: núcleo (`core`) e interfaz de consola (`cli`).
- Modo sesión con journal en disco, verificación por lectura posterior y restauración en
  tres vías.
- Proceso vigía y recuperación al inicio tras un cierre sucio (`--recover`).
- Vista previa y `--dry-run`.
- Ficha de sistema automática y perfiles de hardware como archivos de datos.
- Módulos: energía, prioridad de CPU (IFEO), procesos en segundo plano,
  `GameUserSettings.ini`, NVIDIA (desactivado por defecto) y limpieza manual.
- Comparación A/B con prueba a ciegas e informe HTML autocontenido.
- Fase 2: interfaz gráfica (`gui`, con Slint) con barra de navegación colapsable y las
  pantallas Sesión, Diagnóstico, Comparar y la vista previa de cambios.
- Minimizado automático a la bandeja al abrir el juego, sin overlay ni ventana siempre
  visible, y menú de bandeja (Abrir ventana, Detener).
- Modo `--demo` con backend simulado.

- Lista de optimizaciones en la pantalla Sesión, cada una con su estado: inactiva,
  esperando que se abra el juego, activa, ya estaba así o no aplicada (con el motivo), y un
  resumen arriba.
- Botón "Optimizar y abrir Fortnite" y, con la sesión activa, "Abrir Fortnite".
- Modo completo (`completo=si`, por defecto durante el desarrollo): activa todas las
  optimizaciones, incluidas las opcionales.

- La prioridad de otros programas depende de su tipo: llamadas y captura (Discord, Teams,
  Zoom, OBS…) no se tocan y la lista lo avisa; la sincronización en la nube va a prioridad
  mínima; el resto, un escalón. Solo se baja a quien usa CPU o despierta en segundo plano.
- Opción `--tam AnchoxAlto` para revisar el diseño en otras resoluciones.

### Corregido

- El vigía ya no espera al launcher de Epic para restaurar el `.ini`: solo al juego. Antes,
  con el launcher abierto en la bandeja, la restauración quedaba pendiente.
- El plan de energía solo se cambia si es uno de fábrica de Windows de menos rendimiento
  (Equilibrado o Economizador). Un plan personalizado nunca se toca.

- En ventanas chicas se cortaban la tabla de la vista previa, los botones de Comparar y el
  texto de la tarjeta de video. La barra lateral se colapsa sola en ventanas angostas.
- Si el plan de energía ya es de alto o máximo rendimiento (incluidos los personalizados
  con ese nombre), no se cambia: antes se habría pasado de "Máximo" a "Alto rendimiento".

### Cambiado

- La consola pasa a llamarse `broukenfps-cli.exe`; `broukenfps.exe` es la interfaz gráfica.
