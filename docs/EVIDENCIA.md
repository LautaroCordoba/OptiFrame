# Evidencia de cada ajuste

Clasificación: **sólida** (efecto medible y explicación clara), **débil** (depende del
equipo o el efecto es chico) y **placebo** (no hay motivo para esperar más FPS).

La medición propia (el historial de sesiones con y sin optimización) es la evidencia que
cuenta para cada equipo.

| Ajuste | Evidencia | Fundamento |
| --- | --- | --- |
| Sombras desactivadas | Sólida | Las sombras dinámicas cuestan GPU y CPU en Unreal |
| Distancia de visión cerca | Sólida | Menos objetos que procesar: alivia la CPU |
| Efectos y post-procesado bajos | Sólida | Menos pasadas de renderizado |
| V-Sync desactivado | Sólida | V-Sync agrega latencia de entrada |
| Límite de FPS sostenible | Sólida | Evita picos de carga y estabiliza el tiempo entre frames |
| Resolución 3D fija según la PC y los Hz | Débil | Es la palanca más fuerte si la GPU es el límite, pero cuesta nitidez; el valor sale de una regla propia y la medición decide |
| Resolución dinámica apagada | Débil | Una resolución que cambia en plena partida desparejo el tiempo entre frames |
| NVIDIA Reflex en On (sin Boost) | Débil | Menos latencia de entrada en tarjetas NVIDIA; Boost puede costar FPS |
| Texturas bajas | Débil | Solo ayuda si la memoria de video no alcanza |
| Desenfoque de movimiento desactivado | Débil | Costo chico; es sobre todo preferencia |
| Plan de energía alto rendimiento | Débil | En escritorio el plan equilibrado ya sube la frecuencia bajo carga |
| Prioridad de CPU por IFEO | Débil | Puede ayudar con pocos núcleos si hay programas compitiendo |
| Bajar la prioridad de otros programas | Débil | Depende de qué esté abierto |
| Perfil de NVIDIA | Débil | Con Reflex activo el modo de latencia del driver queda anulado |
| Limpieza de temporales | Placebo | Libera espacio; no cambia los FPS |
| Borrar la caché de shaders | Placebo | Provoca tirones hasta regenerarse; solo sirve si está corrupta |

## Cómo se decide el veredicto de una comparación

- Mínimo 3 corridas por condición; la primera después de cada cambio se descarta.
- Métrica principal: 1 % low = 1000 / promedio del 1 % de frames más lentos.
- Hay diferencia significativa solo si la diferencia entre medias supera 2 veces el mayor
  desvío entre corridas **y** supera el 3 % de la base.
- Nunca se informa un porcentaje sin la cantidad de corridas y la variación.
