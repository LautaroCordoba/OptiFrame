# Componentes de terceros

## Dependencias de Rust

| Componente | Autor | Licencia | Enlace | Uso |
| --- | --- | --- | --- | --- |
| windows-sys 0.59 | Microsoft | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs | Bindings a la API de Windows |
| windows-targets 0.52 | Microsoft | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs | Bibliotecas de importación (dependencia de windows-sys) |

| slint 1.18 | SixtyFPS GmbH | Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0 | https://github.com/slint-ui/slint | Interfaz gráfica (solo el crate `gui`) |
| slint-build 1.18 | SixtyFPS GmbH | Igual que slint | https://github.com/slint-ui/slint | Compila los archivos `.slint` durante el build |

`core` y `cli` no dependen de nada más. La biblioteca estándar de Rust se distribuye bajo
MIT OR Apache-2.0.

La interfaz gráfica está hecha con [Slint](https://slint.dev), usada bajo la licencia
*Slint Royalty-free Desktop, Mobile, and Web Applications License*. La atribución figura
con la insignia "Made with Slint" en el README, que es la página de descarga. Slint trae dependencias propias (winit, femtovg,
glutin, fontdb y otras, en su mayoría MIT, Apache-2.0, BSD o Zlib).

## Íconos, fuentes e imágenes

| Elemento | Autor | Licencia | Nota |
| --- | --- | --- | --- |
| Íconos de trazo fino (`gui/ui/tema.slint`) | Propios del proyecto | La del proyecto | Dibujados para el diseño de referencia; no provienen de un set de terceros |
| Tipografía Segoe UI | Microsoft | Viene con Windows | No se redistribuye: se usa la instalada |

## Herramientas incluidas

| Herramienta | Autor | Licencia | Enlace | Uso |
| --- | --- | --- | --- | --- |
| NVIDIA Profile Inspector 3.0.2.1 | Orbmu2k | MIT | https://github.com/Orbmu2k/nvidiaProfileInspector | Ajustar el perfil de Fortnite del driver de NVIDIA (se extrae a `Archivos de programa\OptiFrame` y se usa sin ventana) |

El texto completo de la licencia está en `herramientas/nvidiaProfileInspector/LICENSE.txt`.
Los identificadores de ajustes del driver provienen del archivo público `NvApiDriverSettings.h`
de NVIDIA (https://github.com/NVIDIA/nvapi, licencia MIT).
