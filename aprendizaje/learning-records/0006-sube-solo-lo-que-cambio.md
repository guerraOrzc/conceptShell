# Subir solo las filas que cambiaron bajó `gpu` de 3.7 a 1.0 ms (lección 0006)

La persona terminó la lección 0006. Implementó `grid.filas_sucias() -> Option<Range<usize>>`, la conversión de filas de texto a filas de píxeles en `main` (por `font.ch`) y `gpu.present(Range)`, que sube con `write_texture` solo un rango (`origin.y` + `height`). Un flag `completo` fuerza la subida completa en el primer fotograma, al cambiar el tamaño o si falla `acquire`. Compiló y midió. Quiz 5 de 5.

## Evidencia

- Error de compilación: pegó el bloque nuevo DENTRO de la llamada vieja `self.queue.write_texture(`, dejando la línea de apertura y su `);`. Salieron 5 errores. El primero ("expected expression, found `let` statement") era el real. Los otros 4 (falta `,`, E0061 con 4 argumentos en vez de 3, E0308 "expected TexelCopyBufferLayout, found ()") eran en cascada. Lo arregló borrando las dos líneas sobrantes. Aprendizaje: leer primero el primer error.
- Mediciones (promedio de unos 15 fotogramas de tecla, tomados de capturas, aproximados), M2 con pantalla Retina de 60 Hz:
  - Paso `gpu`: antes ~3.7 ms, después ~1.0 ms (unas 3.8 veces menos).
  - Latencia de tecla: antes ~7.2 ms, después ~4.5 ms (−2.7 ms, igual al ahorro de `gpu`).
  - `draw`: sin cambio, ~2.5 ms.
  - Una tecla sube `filas px 38` (una fila de texto, 38 px en Retina) en vez de unas 1600 filas de píxeles: unas 40 veces menos datos.
  - Fotogramas en reposo con `filas px 0` aún cuestan 0.1 a 0.2 ms de `gpu`: hay un costo fijo por fotograma. Por eso `gpu` no bajó 40 veces.
- Quiz: 5 de 5.

## Pendiente / no reportado

- La lista visual (letras fantasma, cursor, scroll, resize, clear): la persona no reportó resultados.
- La prueba `seq 1 100000`: no reportada.
- No se sabe si hay fallos visuales (por ejemplo letras fantasma). No se debe asumir que pasó ni que falló.

## Implicaciones

- `Range` (`a..b`, `len`, `is_empty`, `0..0`), slices `&buf[a..b]`, `?` sobre `Option` y `Option::map` / `unwrap_or` se usaron en código real y el quiz salió perfecto. Se pueden usar sin reexplicar, aunque falta verlos fallar en otro contexto.
- Leer el primer error primero ya es un hábito nombrado. Conviene recordarlo en la próxima lección si aparece otra cascada.
- Con `gpu` en ~1 ms, `draw` (~2.5 ms) ahora cuesta más que `gpu`. Es el siguiente costo real.
- Los números salen de capturas y son aproximados. La latencia sigue medida con el cronómetro del programa, no de extremo a extremo.
- Próxima ZPD: lección 0007 "dibuja solo las filas que cambiaron" (la misma idea un paso antes: `draw` repinta solo las filas sucias). Alternativa aún abierta: medir de extremo a extremo con video en cámara lenta (como Dan Luu).

## Quiz

5 de 5.
