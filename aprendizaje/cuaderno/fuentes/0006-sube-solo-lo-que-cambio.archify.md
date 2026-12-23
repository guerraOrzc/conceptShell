# Sesión 6: sube solo lo que cambió {#sesion-6}

Antes subías el fotograma completo a la GPU en cada tecla. Ahora subes **una sola fila de texto**. El paso `gpu` bajó de **~3,7 a ~1,0 ms** (unas 3,8 veces) y la latencia de tecla de **~7,2 a ~4,5 ms**, justo el ahorro de `gpu`. Pero `draw` sigue en ~2,5 ms y ahora cuesta más que `gpu`.

- `grid.filas_sucias()` compara con el fotograma anterior (y las filas viejas y nuevas del cursor) y devuelve un `Option<Range<usize>>`.
- Una tecla sube 38 px de alto en vez de ~1600: unas 40 veces menos datos.
- `gpu` no bajó 40 veces porque cada fotograma tiene un costo fijo (0,1 a 0,2 ms aun sin subir nada).
- Siguiente cuello de botella: `draw`.

@answer scope="Sesión 6 · 9 dic 2026 · etapa 2 de 6, en curso (lección 6) · rama etapa-2-wgpu"
@meta locale=es
@source wgpu title="Queue::write_texture (docs de wgpu)" url=https://docs.rs/wgpu/latest/wgpu/struct.Queue.html#method.write_texture
@source libro title="El tipo Option (libro de Rust)" url=https://book.rustlang-es.org/ch06-01-defining-an-enum.html
@source luu title="Terminal latency (Dan Luu)" url=https://danluu.com/term-latency/

## ¿Cuánto bajó? {#numeros}

```mermaid title="Paso gpu por fotograma de tecla (ms, aproximado)"
xychart-beta
  x-axis ["gpu antes", "gpu después", "draw"]
  y-axis "ms" 0 --> 5
  bar "Media" [3.7, 1.0, 2.5]
```

@callout id=aprox level=warning title="Números aproximados"
Son promedios de unos 15 fotogramas de tecla leídos de capturas de pantalla, en un M2 con pantalla de 60 Hz. Sirven para comparar, no como medida exacta. La latencia sigue siendo la del cronómetro del programa, no de ojo a pantalla.

@facts id=tus-numeros
| gpu | ~3,7 ms antes, ~1,0 ms después (unas 3,8 veces) |
| latencia de tecla | ~7,2 ms antes, ~4,5 ms después (−2,7 ms) |
| draw | sin cambio, ~2,5 ms |
| datos por tecla | `filas px 38` en vez de ~1600 (unas 40 veces menos) |
| fotograma en reposo | `filas px 0`, gpu 0,1 a 0,2 ms (costo fijo) |
| quiz | 5 de 5 |

## ¿Qué cambió en el código? {#codigo}

@workflow id=flujo-filas title="De fila sucia a write_texture"
| lane cpu | CPU |
| lane gpu | GPU |
| grid | filas_sucias · grid.rs | frontend | cpu |
| main | filas a píxeles · main.rs | backend | cpu |
| present | present(Range) · gpu.rs | backend | gpu |
| write | write_texture | security | gpu |
| grid > main | |
| main > present | |
| present > write | |

- `filas_sucias()` devuelve `Option<Range<usize>>`: `None` si nada cambió, `Some(min..max)` si algo cambió.
- `main` multiplica las filas de texto por `font.ch` para obtener filas de píxeles.
- `present` sube solo ese rango con `origin.y` y `height`.
- El flag `completo` fuerza subir todo en el primer fotograma, al cambiar el tamaño o si falla `acquire`.

## ¿Qué Rust usaste? {#rust}

| Idea | Qué hace |
| --- | --- |
| `Range` (`a..b`) | Un rango de números. Tiene `len()` e `is_empty()`; `0..0` es vacío. |
| slice `&buf[a..b]` | Una vista de un pedazo del buffer, sin copiarlo[](source:libro). |
| `?` sobre `Option` | Si es `None`, la función devuelve `None` ahí mismo. |
| `Option::map` / `unwrap_or` | Transforma el valor si existe; si no, usa uno por defecto. |

## El error de compilación {#error}

Pegaste el bloque nuevo **dentro** de la llamada vieja `self.queue.write_texture(`. Salieron 5 errores, pero solo el **primero** era real (`expected expression, found let statement`). Los otros 4 (falta una coma, E0061 con 4 argumentos en vez de 3, E0308 con `()`) eran cascada. Se arregló borrando las dos líneas viejas sobrantes.

@callout id=primer-error level=note title="Regla: lee primero el primer error"
Un error de sintaxis arriba hace que el compilador se confunda más abajo. Arregla el primero y vuelve a compilar antes de mirar el resto.

## ¿Qué falta? {#falta}

@callout id=pendiente level=open-question title="Pendiente: no reportado"
No reportaste la lista visual (letras fantasma, cursor, scroll, resize, clear) ni la prueba `seq 1 100000`. No sabemos si hay fallos visuales; no lo damos por bueno ni por malo.

## Qué aprendimos {#aprendimos}

- Subir solo el rango sucio bajó `gpu` unas 3,8 veces y la latencia en ~2,7 ms.
- No bajó 40 veces porque hay un costo fijo por fotograma.
- `Range`, slices, `?` con `Option` y `map` / `unwrap_or` son herramientas nuevas que ya usas.
- Ahora `draw` (~2,5 ms) cuesta más que `gpu` (~1 ms).

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Por qué `gpu` bajó unas 3,8 veces y no 40 veces?
- [ ] ¿Qué devuelve `filas_sucias()` cuando nada cambió?
- [ ] ¿Cuál era el error real entre los 5 de compilación y por qué los otros eran cascada?

@callout id=siguiente level=note title="Siguiente paso"
Lección 7: dibujar solo las filas que cambiaron (la misma idea, un paso antes). También sigue abierta la medición de extremo a extremo con video en cámara lenta.
