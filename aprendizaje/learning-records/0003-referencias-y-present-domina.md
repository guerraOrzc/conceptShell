# Casi todo el tiempo del fotograma está en present, no en draw (lección 0003)

La persona terminó la lección 0003. Separó su cronómetro en `draw` y `present` en `src/main.rs` y lo ejecutó con `--release`. Con 48 fotogramas: `draw` tuvo media de 2.20 ms (mediana 2.28, máximo 4.47). `present` tuvo media de 11.06 ms (mediana 12.30, máximo 15.18). El total tuvo media de 13.26 ms (mediana 14.62). `present` fue el 83% del tiempo, y 6 de 48 fotogramas pasaron de 16.6 ms. Los dos primeros fotogramas tuvieron `present` ≈ 8 µs, porque todavía no había nada que esperar. Su conclusión: "la mayoría del tiempo es en el present en lugar del draw". Esto es muy probable que sea el vsync: nuestro código de dibujo es barato (unos 2 ms) y la mayor parte del fotograma se gasta esperando a macOS o a la pantalla dentro de `present()`. No está probado al 100%: no revisamos la frecuencia de refresco de la pantalla ni el funcionamiento interno de softbuffer o macOS. Importa porque optimizar `draw` ahora daría muy poco. El problema real es otro: el hilo principal se queda bloqueado unos 11 ms por fotograma dentro de `present`, y eso puede retrasar la respuesta a las teclas (latencia).

## Evidencia

- Separó `draw` y `present` con un cronómetro propio para cada uno, y ejecutó `cargo run --release` (48 fotogramas).
- Los números salieron de su máquina, con la lectura descrita arriba.
- Su conclusión coincide con los números: `present` es el 83% del tiempo.
- Aplicó bien el cambio de la lección: compiló.
- Concepto `&` y `&mut`: aplicó el cambio de la lección correctamente (compiló). Resultado del quiz: todavía no reportado, por tercera vez.

## Implicaciones

- Para la etapa 2 no conviene optimizar `draw`. Enfocarse en:
  - (a) no bloquear el bucle de eventos en `present`: redibujar solo cuando haga falta.
  - (b) la GPU (wgpu) con un modo de presentación adecuado. Medir la latencia, no solo el tiempo por fotograma.
- Antes de decidir, comprobar la frecuencia de refresco de la pantalla y revisar cómo softbuffer presenta en macOS, para confirmar la hipótesis del vsync.
- Próxima lección: incluir recuperación (retrieval) de `&` y `&mut`, y pedir la puntuación del quiz de forma explícita. No dar por sabido el concepto hasta tener esa puntuación.

## Quiz (reportado después)

5 de 5 correctas en el quiz de la lección 3. Eso incluye los repasos espaciados de `match`/`let mut` (lección 1) y de debug vs release (lección 2). Estos temas se consideran firmes: en adelante se repasan poco, y `&`/`&mut` se repasa una vez más en la lección 4.
