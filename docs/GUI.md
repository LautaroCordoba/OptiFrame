# Interfaz gráfica

## Tecnología

La interfaz está hecha con [Slint](https://slint.dev): se compila dentro del `.exe`, no
necesita WebView2 ni ningún componente extra y consume muy poco. La atribución a Slint
figura con su insignia en el README.

## Pantallas

La barra superior tiene cuatro pestañas y el estado de la sesión (sin sesión, sesión
activa, en juego):

| Pestaña | Qué hace |
| --- | --- |
| Sesión | Las manos ASCII, el botón **Abrir Fortnite** y la lista de optimizaciones en un panel lateral |
| Diagnóstico | Ficha del equipo y avisos del análisis (incluida la aceleración por hardware de la GPU de Windows) |
| Historial | Sesiones medidas, y comparación con y sin optimización |
| Configuración | Minimizar sola, medición automática de cada sesión y perfil de NVIDIA (apagado por defecto) |

No hay pantallas de Comparar, Avisos, Backups ni Plan: la comparación es automática (ver
abajo), los avisos salen donde ocurren, todo se restaura solo y no hace falta una
pantalla de planes.

### Sesión

- **Abrir Fortnite** hace todo en un paso: si el juego o el launcher de Epic están
  abiertos los cierra, aplica las optimizaciones y abre Fortnite de cero por el launcher.
  El juego se cierra pidiéndoselo a su ventana (como el botón X), sin abrir ningún handle
  a su proceso; si no se cierra en 20 s, avisa y no lo fuerza. El launcher, que no está
  protegido, se termina si queda en la bandeja.
- No hay vista previa: se aplica directo cuando el hardware y el perfil están validados.
  Con hardware o perfil no validado se mantiene el diálogo de confirmación módulo por
  módulo. Lo que cambia está siempre en la lista de optimizaciones.
- Con el juego abierto el botón pasa a **Detener y restaurar**. Al cerrar el juego la sesión termina sola y todo vuelve a su estado original.

### Estabilidad por encima de 60 FPS

El objetivo del programa es la mayor estabilidad posible por encima de los 60 FPS, mirando
los Hz del monitor. Para eso fija la resolución 3D (un número calculado según la PC y los Hz,
sin resolución dinámica), activa Reflex en On y propone un límite de FPS a partir de las
sesiones medidas.

### La lista de optimizaciones

Cada optimización figura siempre en la lista, con su estado a la vista:

| Estado | Cuándo |
| --- | --- |
| Cambiará | Todavía no hay sesión |
| Esperando el juego | Aplicada, pero el juego la lee al arrancar (`.ini`, prioridad IFEO, perfil de NVIDIA) |
| Activa | Aplicada y verificada |
| Ya estaba así | El sistema ya tenía ese valor |
| No aplicada | No se pudo o no corresponde, y la fila dice el motivo |

### Historial y medición automática

Mientras Fortnite está abierto se miden sus FPS de principio a fin (medidor propio por
ETW, pasivo). Al cerrarlo, la sesión queda guardada como un CSV en
`backup_optimizacion\pruebas`, con la fase de cada frame:

- **Lobby y partida** se separan leyendo el log del juego (`FortniteGame.log`, solo
  lectura, dentro de la lista blanca). Las pantallas de carga no se cuentan. Si no hay
  log, se mide todo junto y se aclara.
- Los números grandes de cada fila (FPS, 1 % low, 0,1 % low) son los de la partida; debajo
  se ve cuántas partidas hubo, cuánto duraron, el tiempo de lobby y si la sesión fue
  "con" (y con cuántas optimizaciones) o "sin" optimización. Cada sesión guarda qué
  optimizaciones estaban activas y qué parámetros de lanzamiento tenía el launcher de Epic
  (solo los lee; no los cambia). Si dos sesiones difieren en eso, el historial lo avisa.
- El `.ini` de Fortnite queda en solo lectura durante la sesión, para que el juego no pise lo
  aplicado, y al terminar vuelve al estado y los valores que tenía antes.
- **Con y sin optimización:** el historial compara solo las sesiones guardadas, sobre el
  1 % low de la partida. Con una sesión de cada tipo ya muestra una comparación
  orientativa y aclara que todavía no es concluyente. Con 3 o más de cada tipo da un
  veredicto: mejora, empeora o "sin diferencia significativa" (la diferencia tiene que
  superar la variación entre sesiones). El botón **Jugar sin optimizar** (que restaura antes
  cualquier sesión activa) abre Fortnite sin aplicar nada para generar las sesiones base.
- **Comparar dos sesiones entre sí:** tocá dos sesiones de la lista. Se ve el cambio de FPS
  promedio, 1 % low y 0,1 % low, y qué optimizaciones tenía una y no la otra.
- **Abrir carpeta** muestra los CSV de las sesiones.

## Distribución: dos ejecutables

- `broukenfps.exe`: interfaz gráfica. Es del subsistema de ventanas, así que no abre
  consola; por eso el proceso vigía (`--watchdog`) y la recuperación (`--recover`) nunca
  muestran nada.
- `broukenfps-cli.exe`: consola, con el mismo núcleo. También mide en vivo:
  `broukenfps-cli.exe --fps [proceso] [segundos]`.

Se descartó un único `.exe` con `--cli` y `AttachConsole`: un programa de ventanas no
tiene consola propia cuando se abre con doble clic, y la entrada por teclado se mezcla
con la del intérprete que lo lanzó. Los dos comparten la carpeta `backup_optimizacion`.

## Estructura

- `gui/ui/tema.slint`: colores, íconos propios y componentes base (botón, casilla, enlace).
- `gui/ui/estado.slint`: el estado que Rust le pasa a las pantallas.
- `gui/ui/app.slint`: ventana principal y pantalla de Configuración.
- `gui/ui/barra_superior.slint`, `sesion.slint`, `diagnostico.slint`, `historial.slint`,
  `vista_previa.slint` (solo para hardware no validado),
  `ascii.slint` (las manos): una pantalla o componente por archivo.
- `gui/src/motor.rs`: el trait `Motor` (los comandos que la ventana le pide al núcleo) y
  su implementación real. `gui/src/simulado.rs`: backend simulado.
- `gui/src/medicion.rs`: medición automática de cada sesión de juego.
- `gui/src/ascii.rs` y `animacion.rs`: las manos (`manos.txt`) y su animación.
- `gui/src/bandeja.rs`: bandeja del sistema, ocultar y mostrar la ventana, prioridad propia.
- Núcleo: `core/src/etw.rs` (medidor), `partida.rs` (lobby y partida), `historial.rs`
  (CSV de sesiones) y `compare.rs` (reglas de la comparación).

## Probar la interfaz sin tocar el sistema

```bash
.\target\release\broukenfps.exe --demo
```

Todo lo que se ve en ese modo va marcado "Datos de ejemplo". Escenas disponibles después
de `--demo`: `sesion`, `activa`, `jugando`, `vista`, `diagnostico`, `lista`. Con
`--captura archivo.bmp` guarda una imagen de la ventana y sale; `--pagina N` elige la
pestaña (0 Sesión, 1 Diagnóstico, 2 Historial, 3 Configuración) y `--tam AnchoxAlto` el
tamaño.

## Estilo "Foco"

Fondo casi negro, una luz suave detrás de las manos, grano de película y un único acento
violeta en el halo del botón. El botón principal es claro con texto oscuro.

- **Manos:** el arte ASCII de "La creación de Adán" (200 columnas por 23 filas, el mismo
  del diseño de referencia), con el hueco entre los dos dedos índice sobre el botón. Los
  dibujos no se mueven: solo cambian algunos caracteres.
- **Sin sombras ni desenfoque:** dibujar menos es lo que mantiene el consumo bajo. El halo
  del botón son tres pastillas translúcidas.
- **Grano:** una textura de 160×160 que genera Rust al arrancar y se repite en mosaico.

### La animación y su costo

La única animación son los caracteres de las manos (4 cuadros por segundo). Corre solo
con la ventana a la vista, sin minimizar y con el juego cerrado; detenida no hay ningún
temporizador y se reanuda al mover el mouse o al abrir la ventana. Con el juego abierto
la ventana está oculta en la bandeja y el programa casi no usa procesador.

## Accesibilidad

Contraste de texto de 4,5:1 o más, foco de teclado visible, nombre accesible en cada
control y navegación con Tab, Enter y Espacio. Todo estado lleva ícono o texto, nunca solo
color. El tamaño mínimo de la ventana es 940×620.
