# Seguridad

## Qué hace el programa con privilegios de administrador

- Escribe dos valores de registro: `PerfOptions\CpuPriorityClass` bajo la clave IFEO de
  `FortniteClient-Win64-Shipping.exe`, y la preferencia de GPU de ese ejecutable en
  `HKCU\Software\Microsoft\DirectX\UserGpuPreferences`.
- Cambia ajustes del perfil de Fortnite en el driver de NVIDIA, si se activa.
- Cierra Fortnite y el launcher de Epic cuando tocás **Abrir Fortnite** con ellos abiertos,
  y los programas que marques en **Cerrar al jugar**.
- Durante una sesión crea una tarea de Windows que restaura al iniciar sesión.
- Cambia el plan de energía activo.
- Edita claves existentes de `GameUserSettings.ini`.
- Baja la prioridad de los programas que el usuario elija.

Todas las rutas y claves están en una lista blanca cerrada
(`core/src/lista_blanca.rs`). No hay conexiones de red.

Lo que se ejecuta con permisos de administrador y no es el propio `.exe` (herramienta de
NVIDIA y copia de recuperación) va en `Archivos de programa\OptiFrame`, y las herramientas
de Windows se llaman con su ruta completa.

## Cómo reportar una vulnerabilidad

No abras un issue público. Usá el reporte privado de vulnerabilidades de GitHub
(pestaña Security del repositorio). Incluí la versión del programa, la de Windows y los
pasos para reproducir.

Se consideran vulnerabilidades, entre otras: escribir fuera de la lista blanca, seguir
enlaces simbólicos, no restaurar el estado original, o cualquier forma de usar el
programa para elevar privilegios.

## Binarios

El ejecutable no está firmado. Cada release publica su SHA256; si no coincide, no lo
ejecutes. Antivirus y SmartScreen pueden dar falsos positivos porque el programa pide
administrador y edita el registro.
