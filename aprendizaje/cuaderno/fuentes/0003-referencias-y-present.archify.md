# Sesión 3: casi todo el tiempo se va esperando en present {#sesion-3}

Separaste el cronómetro en `draw` y `present` y viste que **`present` ocupa el 83 % del fotograma**. Tus palabras: «la mayoría del tiempo es en el present en lugar del draw».

- Dibujar (CPU) es barato: 2,2 ms de media. Lo que tarda es `present`: 11,1 ms.
- `&` presta un dato para **leer**; `&mut` lo presta para **modificar**. Es un préstamo, no una copia.
- Por eso `draw` recibe el buffer de píxeles prestado (`&mut buf`) y no lo copia en cada fotograma.
- Optimizar `draw` ya no es lo primero. El hilo principal se queda **bloqueado** esperando en `present`, y eso puede retrasar las teclas.

@answer scope="Sesión 3 · 8 dic 2026 · etapa 2 de 6, en curso (lección 3)"
@meta locale=es
@source budget title="Rendering Performance (web.dev)" url=https://web.dev/articles/rendering-performance
@source libro title="Referencias y préstamos (libro de Rust, cap. 4.2)" url=https://book.rustlang-es.org/ch04-02-references-and-borrowing.html

## ¿Dónde se va el tiempo de un fotograma? {#tiempo}

A 60 Hz hay unos 16,6 ms por fotograma[](source:budget). Estos son tus números en release: 48 fotogramas.

@metric id=draw label="draw: media por fotograma" value=2.2 limit=16.6 unit=ms note="Dibujar la grilla en el buffer es barato."

@metric id=present label="present: media por fotograma" value=11.1 limit=16.6 unit=ms note="83 % del fotograma se va aquí."

@metric id=total label="Total (draw + present): media" value=13.3 limit=16.6 unit=ms note="6 de 48 fotogramas pasaron de 16,6 ms."

```mermaid title="draw contra present, en ms"
xychart-beta
  x-axis ["Media", "Mediana", "Máximo"]
  y-axis "ms" 0 --> 17
  bar "draw" [2.20, 2.28, 4.47]
  bar "present" [11.06, 12.30, 15.18]
```

@facts id=tus-numeros
| draw · media / mediana / máximo | 2,20 ms / 2,28 ms / 4,47 ms |
| present · media / mediana / máximo | 11,06 ms / 12,30 ms / 15,18 ms |
| Total · media / mediana | 13,26 ms / 14,62 ms |
| Parte del fotograma en present | 83 % |
| Fotogramas sobre 16,6 ms | 6 de 48 |
| Los 2 primeros fotogramas | present de unos 8 µs |

## ¿Qué se presta en un fotograma? {#prestamo}

@workflow id=flujo-prestamo title="Préstamos en un fotograma"
| lane main | main.rs |
| lane draw | render.rs |
| lane pantalla | Pantalla |
| buffer | buffer_mut() · main.rs:87 | frontend | main |
| llamar | font.draw(&mut buf, …, &self.grid) · main.rs:89 | security | main |
| dibujar | draw(&mut self, buf: &mut [u32], width, grid: &Grid) · render.rs:24 | backend | draw |
| presentar | buf.present() · main.rs:92 | backend | main |
| espera | El hilo espera a la pantalla (probable vsync) | external | pantalla |
| buffer > llamar | tú eres el dueño |
| llamar > dibujar | presta &mut buf y &self.grid | emphasis |
| dibujar > presentar | devuelve el préstamo |
| presentar > espera | buf va a la ventana | emphasis |

@steps id=pasos-prestamo
| p1 | buffer_mut() | `main.rs` línea 87 te da el buffer de píxeles; el dueño es `buf`. | flujo-prestamo | buffer |
| p2 | draw(&mut buf, …, &self.grid) | Línea 89: presta el buffer para **modificar** y la grilla solo para **leer**. | flujo-prestamo | llamar |
| p3 | draw termina | `render.rs` línea 24: pinta en el buffer prestado; al volver, el préstamo se acaba. | flujo-prestamo | dibujar |
| p4 | buf.present() | Línea 92: manda el buffer a la ventana. | flujo-prestamo | presentar |
| p5 | Espera | El hilo principal se bloquea aquí unos 11 ms (media). | flujo-prestamo | espera |

## ¿Qué cambia entre & y &mut? {#referencias}

| Referencia | Qué permite | Parecido en JS |
| --- | --- | --- |
| `&grid` | Leer, no cambiar. Puede haber muchas a la vez. | Pasar un objeto que prometes no tocar (como `Object.freeze`, pero lo revisa el compilador). |
| `&mut buf` | Leer y cambiar. Solo una a la vez, y sin `&` activas. | Pasar el arreglo y que la función lo modifique; en JS nadie te frena si dos lo tocan, en Rust sí. |
| Sin `&` (por valor) | Se entrega el dato: ya no es tuyo (o se copia). | Parecido a pasar un número; con un arreglo grande, copiarlo cada fotograma sería caro. |

Regla de oro: **una `&mut` o muchas `&`, nunca las dos a la vez**. Así no hay dos que cambien el mismo dato a la vez.

## ¿Qué probamos de la hipótesis? {#hipotesis}

@callout id=hipotesis level=note title="Hipótesis de la entrada 0002: ahora «muy probable»"
En la 0002 pensamos que `buf.present()` espera el refresco de la pantalla (vsync). Evidencia: `present` ocupa el 83 % del fotograma (11,06 ms de media, hasta 15,18 ms) y `draw` solo 2,2 ms. Los 2 primeros fotogramas tuvieron `present` de unos 8 µs, cuando todavía no había nada que esperar. No es 100 % seguro: falta revisar la frecuencia de la pantalla y cómo lo hace macOS por dentro.

## Qué aprendimos {#aprendimos}

- La CPU casi no trabaja: dibujar cuesta 2,2 ms. Compilar mejor no arregla la espera.
- El hilo principal está **bloqueado** dentro de `present`. Mientras espera, una tecla puede tardar en atenderse (latencia).
- Prestar con `&` y `&mut` evita copiar el buffer de píxeles cada fotograma; por eso es rápido.

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Qué diferencia hay entre `&` y `&mut`, y cuál usa `draw` para el buffer?
- [ ] ¿Por qué `&mut buf` no se copia en cada fotograma?
- [ ] Si `present` toma 11 ms y `draw` 2 ms, ¿conviene optimizar `draw`? ¿Por qué?

## ¿Dónde sigo leyendo? {#enlaces}

- Referencias y préstamos: [libro de Rust](source:libro).
- Presupuesto de un fotograma: [Rendering Performance](source:budget).

@callout id=siguiente level=note title="Siguiente paso"
No bloquear el hilo principal: dibujar solo cuando haga falta, medir la latencia, y camino a wgpu (GPU).
