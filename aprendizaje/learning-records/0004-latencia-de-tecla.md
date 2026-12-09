# La latencia de tecla es unos 17 ms, y casi todo está en present (lección 0004)

La persona terminó la lección 0004. Añadió `tecla: Option<Instant>` a `App`, guardó la hora en `KeyboardInput` y la imprimió con `if let Some(t0) = self.tecla.take()` después de `present`. Compiló y funcionó, así que ya usa `Option`, `if let` y `.take()` en código real. Con 8 pulsaciones y `--release`, la latencia tuvo media de 16.95 ms (mediana 17.81, mínimo 7.60, máximo 20.42). En esos mismos fotogramas, `draw` tuvo media de 2.65 ms y `present` media de 13.21 ms.

## Evidencia

- Añadió el campo, guardó `Some(Instant::now())` antes de `r.pty.write` e imprimió con `if let Some(t0) = self.tecla.take()` después de `present`.
- Compiló y la medición salió en su máquina, con `cargo run --release` (8 pulsaciones).
- Los números salen de la misma línea de latencia y de los tiempos de `draw` y `present` de esos fotogramas.

## Implicaciones

- La latencia menos (draw + present) da unos 1.1 ms de media (entre 0.7 y 1.9 ms). Es decir, el camino de la tecla (input.rs, PTY, eco de zsh, hilo lector, parser) cuesta solo cerca de 1 ms. El costo grande está en el fotograma.
- `present` es cerca del 78% de la latencia de tecla. Es el mismo culpable de la lección 0003, y ahora se ve que afecta a quien escribe.
- La pulsación de 7.60 ms ocurrió cuando `present` duró solo 6.2 ms, sin esperar un refresco completo. Muestra cuánto podría bajar la latencia.
- Próxima ZPD: atacar la espera dentro de `present`. Opciones para la lección 5:
  - (a) redibujar solo cuando hay algo nuevo, y no bloquear el bucle de eventos;
  - (b) el camino a wgpu con sus modos de presentación (Fifo frente a Mailbox o Immediate).
  - Medir el resultado con la misma línea de latencia.
- Contexto: Dan Luu midió (Mac de 2014, en reposo) medianas de unos 6 ms en Terminal.app y unos 44 ms en iTerm2, también sin contar el scan-out. Son otras máquinas y otro método, así que sirven como escala y no como ranking.

## Quiz

5 de 5. `Option`, `if let`, `take` y `&mut` cuentan como firmes.

## Dato de hardware

La máquina es un MacBook con M2 y pantalla Liquid Retina, sin ProMotion, así que refresca a 60 Hz: un frame dura 16.6 ms. Encaja con la espera que vemos en `present`.
