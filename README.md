# OptiFrame · Optimizador para Fortnite

Optimizador de sesión para Windows 10/11 pensado para Fortnite en hardware modesto.
Mejora la estabilidad de los FPS (1 % low) y reduce tirones e input lag, **midiendo el
efecto real** de lo que cambia.

> Proyecto independiente, no afiliado a Epic Games ni a NVIDIA.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-light.svg)](https://slint.dev)

[English summary](README.en.md)

## Licencia

Software **propietario**, no de código abierto: todos los derechos reservados. El código
fuente es privado y no se otorga permiso para copiarlo ni redistribuirlo. Ver
[LICENSE](LICENSE) y [THIRD_PARTY.md](THIRD_PARTY.md) para los componentes de terceros.

## Idea central: modo sesión

Las optimizaciones solo están activas mientras el programa está abierto. Al salir, todo
vuelve al estado original. Nada queda modificado de forma permanente.

## Qué hace

- Arma solo una ficha del equipo (CPU, GPU, memoria, disco, Windows, plan de energía).
- Elige un perfil según el hardware. Primer perfil validado: Core i3-7100 + GTX 1050.
- La ventana aplica directo y muestra cada cambio en su lista; la consola muestra antes una
  vista previa (ajuste, valor actual, valor nuevo, evidencia) y pide confirmación.
- Ajusta claves existentes de `GameUserSettings.ini`, el plan de energía y la prioridad de
  CPU del juego (clave IFEO, se aplica al crear el proceso).
- Le pide a Windows que Fortnite use la GPU de alto rendimiento y, si lo activás, ajusta el
  perfil de Fortnite en el driver de NVIDIA.
- Lee cada valor después de escribirlo; si no coincide, lo revierte.
- Mide los FPS de cada sesión de juego de principio a fin (medidor propio, pasivo), separa
  el lobby de la partida y guarda cada sesión en un historial exportable (CSV).
- Compara solo, con las sesiones del historial, jugar con y sin optimización y da un
  veredicto honesto, incluido "sin diferencia significativa".
- Genera un informe HTML autocontenido (desde la consola).

## Qué NO hace

- No inyecta código, no lee ni escribe la memoria del juego y no abre handles al proceso
  del juego.
- No interfiere con EasyAntiCheat ni modifica archivos del juego fuera de la configuración
  del usuario.
- No gestiona parámetros de lanzamiento ni toca servicios. Solo cierra Fortnite y el
  launcher de Epic cuando tocás **Abrir Fortnite** con ellos abiertos, para abrirlos de cero,
  y los programas que marques en **Configuración > Cerrar al jugar** (no vienen marcados y
  no se vuelven a abrir solos).
- No se conecta a internet: sin telemetría, sin descargas, sin autoactualización. Lo único
  que lee del juego es su log (`FortniteGame.log`), solo lectura, y los eventos ETW de
  presentación de frames.
- No promete cifras de FPS.
- No activa el Modo Rendimiento por vos: lo detecta y te indica cómo activarlo.

## Requisitos

- Windows 10 u 11 de 64 bits y permisos de administrador.
- Fortnite ejecutado al menos una vez (para que exista su archivo de configuración).

## Cómo compilar

1. Instalá [Rust](https://rustup.rs) estable (1.74 o superior) con el toolchain
   `x86_64-pc-windows-msvc` y las Build Tools de Visual Studio con C++.
2. Compilá:

```bash
cargo build --release
```

Quedan dos ejecutables en `target\release\`, cada uno con el manifiesto de elevación
embebido:

- `optiframe.exe`: la interfaz gráfica.
- `optiframe-cli.exe`: la consola.

Los dos usan el mismo núcleo y la misma carpeta de datos. Solo puede haber uno abierto a la
vez.

## Cómo usar

Abrí `optiframe.exe` y aceptá el aviso de administrador. El programa analiza el equipo
solo; desde la pantalla Sesión tocás **Abrir Fortnite**: cierra el juego y el launcher si
están abiertos, aplica las optimizaciones y abre el juego. Al abrirlo la ventana se oculta
sola en la bandeja del sistema, y al cerrar el juego vuelve. En **Historial** queda cada
sesión medida, con los números de la partida y la comparación con y sin optimización.
Detalles en [docs/GUI.md](docs/GUI.md).

Para ver la interfaz con datos de ejemplo, sin tocar nada del sistema:

```bash
.\target\release\optiframe.exe --demo
```

La consola (`optiframe-cli.exe`) ofrece lo mismo con un menú numerado, más lo que la
ventana no tiene (limpieza manual, informe HTML y la comparación guiada A/B). Con
`--fps [proceso] [segundos]` mide los FPS en vivo:

1. Iniciar sesión de optimización
2. Diagnóstico
3. Comparar antes/después
4. Configuración
5. Revertir / recuperar ahora
6. Limpieza manual
7. Generar informe
8. Salir (restaura)

### Probar sin modificar nada

```bash
.\target\release\optiframe-cli.exe --dry-run
```

Muestra el diagnóstico y la vista previa de cambios sin escribir nada en el sistema.

## Si algo falla: cómo recuperar

Antes de cada cambio el programa guarda el valor original en un journal
(`backup_optimizacion\session.txt`). Hay cuatro redes de seguridad:

1. Al salir (opción 8, cerrar la ventana, Ctrl+C) se restaura todo.
2. Un proceso vigía restaura si el programa se cierra a la fuerza.
3. Al próximo inicio, si quedó un journal, se restaura antes de hacer cualquier otra cosa. Si
   se apaga la PC en plena sesión, una tarea de Windows lo hace al iniciar sesión; se crea al
   empezar la sesión y se borra sola cuando ya no hay nada que restaurar.
4. A mano, en cualquier momento:

```bash
.\target\release\optiframe.exe --recover
```

También queda una copia exacta del `.ini` en `backup_optimizacion\` y, si Windows lo
permite, un punto de restauración del sistema.

Si durante la sesión cambiaste un ajuste desde el menú del juego, el programa **conserva
tu valor** y te lo avisa.

## Evidencia de cada ajuste

| Ajuste | Evidencia | Impacto esperado | Riesgo |
| --- | --- | --- | --- |
| Sombras desactivadas | Sólida | Menos carga de GPU y CPU | Ninguno: se revierte |
| Distancia de visión cerca | Sólida | Menos carga de CPU | Se ven menos objetos lejanos |
| Efectos y post-procesado bajos | Sólida | Menos carga de GPU | Solo visual |
| V-Sync desactivado | Sólida | Menos input lag | Puede aparecer tearing |
| Límite de FPS sostenible | Sólida | Tiempo entre frames más parejo | Ninguno |
| Texturas bajas | Débil | Ayuda si falta memoria de video | Solo visual |
| Desenfoque de movimiento desactivado | Débil | Costo de GPU pequeño | Ninguno |
| Plan de energía alto rendimiento | Débil | Poco en PC de escritorio | Más consumo eléctrico |
| Prioridad de CPU del juego (IFEO) | Débil | Puede ayudar con poca CPU | Ver "Riesgos" |
| Bajar prioridad a otros programas | Débil | Depende de qué esté abierto | Esos programas van más lento |
| Perfil de NVIDIA | Débil | Pequeño; Reflex anula parte | Suma cerca de un minuto por sesión |
| Limpieza de temporales | Placebo | Solo libera espacio | Ninguno |
| Borrar caché de shaders | Placebo | Solo si está corrupta | Tirones hasta regenerarla |

El detalle de cada ajuste está en [docs/EVIDENCIA.md](docs/EVIDENCIA.md).

## Riesgos

- **IFEO y EasyAntiCheat.** La prioridad de CPU usa la clave de registro IFEO
  `PerfOptions`. Epic no tiene una postura oficial sobre esta clave. El programa la borra
  en cuanto el juego arranca, pero el riesgo de usarla es tuyo. Se puede desactivar en
  Configuración.
- **Registro de Windows.** Se escriben esa clave y la preferencia de GPU de Fortnite de tu
  usuario, dentro de una lista blanca cerrada, y se restauran al salir.
- **Archivos fuera de su carpeta.** En `Archivos de programa\OptiFrame` quedan la
  herramienta de NVIDIA y una copia del programa para recuperar. Se puede borrar esa carpeta
  cuando no haya una sesión activa.
- **Antivirus y SmartScreen.** El ejecutable pide administrador, edita el registro y no
  está firmado: puede generar falsos positivos o el aviso de SmartScreen. Compará el
  SHA256 publicado en cada release o compilalo vos mismo.
- **Uso bajo tu responsabilidad.** El programa se entrega sin garantías.
