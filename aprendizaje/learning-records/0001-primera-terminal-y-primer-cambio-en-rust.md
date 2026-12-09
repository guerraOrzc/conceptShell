# Primera terminal propia y primer cambio en Rust (lección 0001)

La persona ya ejecuta su propia terminal con `cargo run`. Sabe encontrar una constante en código real de Rust (`pub const BG` en `src/grid.rs`, línea 4), cambiarla a azul marino y volver a compilar para ver el resultado. Esto importa porque ya tiene el ciclo básico de editar, compilar y probar, y eso es lo que usará en todo el proyecto.

## Evidencia

- Leyó el resumen de la etapa 1 y ejecutó `cargo run` en su propia terminal. Dijo que "se veía bien" (letras, colores y escritura funcionaban).
- Completó el ejercicio de la lección 0001: cambió `BG` a un color propio (`0x29140E`, marrón muy oscuro) y luego a azul marino (`0x0b2a4a`); vio cada cambio al recompilar.
- Tropiezo: `cargo: command not found` en una shell abierta antes de instalar Rust. Se arregla con `. "$HOME/.cargo/env"`. Las shells nuevas no tienen este problema, porque `~/.zshenv` carga ese archivo.
- Resultado del quiz de la lección: no reportado. Por eso `match`, `struct` y `let mut` no se dan por sabidos todavía.

## Implicaciones

- Próxima zona de desarrollo: etapa 2 (GPU con wgpu y medir velocidad). Necesita solo lo básico de ownership y préstamos (`&`).
- Antes o durante la lección 2, repasar con preguntas de memoria (retrieval practice) `match`, `struct` y `let mut`, espaciando la práctica.
- La siguiente lección debe enfocarse en UN solo concepto que el código de la etapa 2 necesite.
