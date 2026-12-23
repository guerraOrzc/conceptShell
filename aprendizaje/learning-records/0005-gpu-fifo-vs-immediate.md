# Fifo e Immediate dan casi igual, y la espera ya no está dentro del cronómetro (lección 0005)

La persona terminó la lección 0005. Escribió `modo_present()` con `std::env::var("PRESENT").unwrap_or_default()` y `match modo.as_str()`. Compiló y funcionó, así que ya usa enums, `Result` y `match` sobre `&str` en código real. Con la ventana enfocada y `--release`, Fifo dio una latencia media de 6.61 ms y Immediate de 6.23 ms. La diferencia es menor que la variación, así que no se puede decir que uno sea mejor. La base con softbuffer fue de 16.95 ms.

## Evidencia

- Escribió `modo_present()` y compiló sin errores. El programa funcionó con `PRESENT=immediate` y sin la variable.
- Midió en su propia ventana. Fifo: 16 teclas, media 6.61 ms (mediana 6.88, rango 4.16 a 8.80). Immediate: 12 teclas, media 6.23 ms (mediana 6.54, rango 2.68 a 7.70).
- Quiz: 5 de 5 (enums, `Result`, `match`, Fifo frente a Immediate, y `Option` de la lección 4).

## Implicaciones

- Los enums ya son firmes. Se pueden usar en las siguientes lecciones sin volver a explicarlos.
- La medición ya no es la misma que con softbuffer. Con softbuffer, `present()` bloqueaba, así que la espera del refresco estaba dentro del cronómetro. Con wgpu, `present()` solo encola el fotograma. La espera hasta que la pantalla lo muestra (hasta 16.6 ms con Fifo) ocurre después de parar el cronómetro. Parte de la baja de 17 a 6.5 ms es real (el hilo principal ya no se bloquea en cada fotograma) y parte es que el punto final se movió. La latencia real de foto a ojo necesita medición externa, por ejemplo video en cámara lenta a 240 fps, como hizo Dan Luu.
- Los picos de `acquire` son normales en la mayoría de los fotogramas (menos de 0.2 ms). Aparecen picos de 13 a 15 ms con Fifo y de 29 a 32 ms con Immediate, pero solo en fotogramas sin línea de tecla. Probablemente pasan mientras se mantiene una tecla, porque los fotogramas seguidos llenan la cola de 2. Es inferencia de Claude y no está verificada.
- `gpu` (`write_texture` + render + `present`) ahora cuesta de 2 a 4 ms. Sube el fotograma completo cada vez (hasta unos 17 MB en la resolución Retina de 2560×1664), aunque solo cambie una letra. Es el siguiente costo real.
- Los colores están bien. El fondo sigue azul marino (0x0b2a4a), así que el orden de bytes de `Bgra8Unorm` es correcto. No se vio tearing con Immediate.
- Próxima ZPD, dos opciones:
  - (a) Medición de extremo a extremo con video en cámara lenta: softbuffer (rama main) frente a wgpu.
  - (b) Subir solo las filas que cambiaron (dirty rows) para bajar los 2 a 4 ms de `gpu`. Esto introduce `Vec`, rangos y bucles. Después vendría dibujar los glifos en la GPU.

## Quiz

5 de 5. Enums, `Result`, `match`, Fifo frente a Immediate y `Option` son firmes.
