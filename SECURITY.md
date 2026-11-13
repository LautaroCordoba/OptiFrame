# Seguridad

## Qué hace el programa con privilegios de administrador

- Escribe una sola clave de registro: `PerfOptions\CpuPriorityClass` bajo la clave IFEO de
  `FortniteClient-Win64-Shipping.exe`.
- Cambia el plan de energía activo.
- Edita claves existentes de `GameUserSettings.ini`.
- Baja la prioridad de los programas que el usuario elija.

Todas las rutas y claves están en una lista blanca cerrada
(`core/src/lista_blanca.rs`). No hay conexiones de red.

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
