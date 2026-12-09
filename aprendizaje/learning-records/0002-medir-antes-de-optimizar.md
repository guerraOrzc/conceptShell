# Medir el dibujo con Instant y comparar debug contra release (lección 0002)

La persona terminó la lección 0002 sola. Escribió a mano en su `src/main.rs` el código de medición: `use std::time::Instant;` (línea 14), `let t = Instant::now();` (línea 88) y `eprintln!("frame; {:?}",t.elapsed());` (línea 91). Entiende que un `use` trae un nombre al ámbito y que `eprintln!` con `!` es una macro. Esto importa porque ya puede agregar mediciones a código real sin copiarlas de otro lado. También sabe que un build de debug no está optimizado, así que mide siempre con `--release`.

## Evidencia

- Escribió las tres líneas de medición a mano, en su archivo real (no copiadas y pegadas).
- Ejecutó `cargo run` y `cargo run --release`. Dijo que la diferencia entre los dos es grande con release.
- No reportó los números exactos. La lección 3 debe pedirlos primero, porque son la línea base antes de la GPU.
- Resultado del quiz: no reportado. El repaso de `match` y `let mut` ocurrió dentro del quiz, pero no se sabe el resultado. No se dan por sabidos todavía.

## Implicaciones

- Próxima zona de desarrollo: seguir en la etapa 2. Antes de pasar a la GPU (wgpu), encontrar DÓNDE se gasta el tiempo de cada fotograma: qué parte de `render.rs` cuesta más.
- Para la lección 3, enfocarse en UN concepto: las referencias `&` y `&mut`, leídas en el código de dibujo (ya se ven en `&mut buf` y en `&self.grid`). Eso lleva de forma natural a bucles y a préstamos.
- Pedir los números de debug y release de la lección 0002 antes de empezar, como línea base.
- Repasar `match` y `let mut` con preguntas de memoria, espaciadas, como indica el registro 0001, si el quiz no se reportó.

## Números reales (reportados después)

37 frames de cada uno, en la pantalla Retina del alumno:
- Debug: media 27.6 ms, mediana 29.4 ms, máximo 39.5 ms. 33 de 37 pasan de 16.6 ms.
- Release: media 12.4 ms, mediana 14.2 ms, máximo 16.9 ms. Solo 1 de 37 pasa de 16.6 ms.
- Release es unas 2.2 veces más rápido de media, mucho menos que el ~10x típico del código puro.
- En release los tiempos se amontonan justo por debajo de 16.6 ms. La sospecha es que `buf.present()` espera al refresco de la pantalla o al compositor, y ese tiempo está dentro del cronómetro.
- Para comprobarlo, la lección 3 empieza separando el tiempo de `draw` y el de `present`.
