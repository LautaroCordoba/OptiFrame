# Cómo contribuir

El proyecto es propietario (ver [LICENSE](LICENSE)). **No se aceptan contribuciones
externas sin un acuerdo previo y por escrito con el titular** (por ejemplo, una cesión de
derechos): sin él, el código aportado no podría incluirse en un producto comercial. Las
reglas de abajo valen para quien ya tenga ese acuerdo.

## Reglas que no se negocian

1. **Sin evasión de anticheat.** Nada de inyección, lectura o escritura de memoria del
   juego, handles al proceso del juego ni cambios en archivos del juego fuera de la
   configuración del usuario.
2. **Sin telemetría oculta.** La versión base no hace conexiones de red.
3. **Todo cambio debe ser reversible.** Un ajuste nuevo es un caso más de `Ajuste` en
   `core/src/session.rs`, así pasa por el journal, la verificación y la restauración en
   tres vías.
4. **Todo cambio lleva tests.** La lógica se prueba con el backend simulado, sin tocar el
   registro real.
5. **No inventar.** Claves de `.ini`, IDs de NVIDIA, valores de registro y argumentos de
   herramientas externas solo entran si están verificados.
6. **Lista blanca cerrada.** Una ruta o clave nueva se agrega a
   `core/src/lista_blanca.rs` y se justifica en el pull request.
7. Sin `unwrap()` ni `expect()` fuera de los tests; errores con `Result<T, AppError>`.
8. `core` depende solo de `windows-sys` y de la biblioteca estándar.

## Antes de abrir un pull request

```bash
cargo fmt --all --check
```

```bash
cargo clippy --all-targets -- -D warnings
```

```bash
cargo test
```

## Perfiles de hardware

Un perfil nuevo es un archivo en `perfiles/`. Queda etiquetado NO VALIDADO hasta que
alguien lo pruebe en ese hardware y adjunte la comparación del historial (con y sin optimización).
