# Sesión 2: mide antes de optimizar {#sesion-2}

Pusiste un cronómetro en cada fotograma de tu terminal y viste que **`--release` es mucho más rápido que debug**. Primero se mide; después se optimiza.

- `use` trae algo de otro lugar, como `import` en JS: `use std::time::Instant;`.
- `Instant::now()` y `.elapsed()` funcionan como `performance.now()`: marcas el inicio y luego preguntas cuánto pasó.
- Un nombre con `!` (`eprintln!`) es una macro; escribe en stderr, el canal de avisos, no en tu ventana.
- Debug compila rápido pero sin optimizar; release tarda más en compilar y corre más rápido. Mide siempre en release.

@answer scope="Sesión 2 · 7 dic 2026 · etapa 2 de 6, en curso (lección 2)"
@meta locale=es
@source budget title="Rendering Performance (web.dev)" url=https://web.dev/articles/rendering-performance
@source dluu title="Terminal latency (Dan Luu)" url=https://danluu.com/term-latency/

## ¿Qué pasa en un fotograma con el cronómetro? {#flujo}

@workflow id=fotograma title="Un fotograma, con cronómetro"
| lane inicio | Evento |
| lane medir | Lo que mides |
| lane salida | Resultado |
| evento | RedrawRequested · línea 82 | frontend | inicio |
| ahora | Instant::now() · línea 88 | security | medir |
| dibujar | font.draw en el buffer · línea 89 | backend | medir |
| mostrar | buf.present() · línea 90 | backend | medir |
| medida | t.elapsed() · línea 91 | security | salida |
| aviso | eprintln! a stderr · línea 91 | external | salida |
| evento > ahora | pide dibujar | 
| ahora > dibujar | arranca el reloj |
| dibujar > mostrar | celdas a píxeles |
| mostrar > medida | para el reloj | emphasis |
| medida > aviso | duración | emphasis |

@steps id=pasos-fotograma
| p1 | RedrawRequested | winit pide dibujar la ventana otra vez (`main.rs`, línea 82). | fotograma | evento |
| p2 | Instant::now() | Guarda la hora de inicio en `t`, justo antes de dibujar (línea 88). | fotograma | ahora |
| p3 | font.draw | Pinta la grilla en el buffer de píxeles, en CPU (línea 89). | fotograma | dibujar |
| p4 | buf.present() | Muestra ese buffer en la ventana (línea 90). | fotograma | mostrar |
| p5 | t.elapsed() | Calcula cuánto pasó desde `t` (línea 91). | fotograma | medida |
| p6 | eprintln! | Imprime en stderr: sale en la terminal donde ejecutaste `cargo run`, no en la ventana nueva. | fotograma | aviso |

## ¿Qué hace distinto el compilador en debug y en release? {#debug-release}

| Debug (`cargo run`) | Release (`cargo run --release`) |
| --- | --- |
| Compila rápido {good:Rápido de compilar} | Compila más lento {caution:Tarda más} |
| Casi no optimiza el código {bad:Lento al correr} | Optimiza: junta, quita y reordena pasos {good:Rápido al correr} |
| Guarda información para depurar (nombres, líneas) | Casi no guarda información de depuración |
| Sirve para escribir y arreglar errores | Sirve para medir velocidad de verdad |

## ¿Cuánto cabe en un fotograma? {#presupuesto}

A 60 Hz hay unos 16,6 ms por fotograma[](source:budget). Si dibujar tarda más, se nota. Estos son tus números: 37 fotogramas en cada modo, en pantalla Retina.

@metric id=presupuesto-debug label="Debug: media por fotograma" value=27.6 limit=16.6 unit=ms note="Se pasa del presupuesto: 33 de 37 fotogramas tardaron más de 16,6 ms."

@metric id=presupuesto-release label="Release: media por fotograma" value=12.4 limit=16.6 unit=ms note="Cabe en el presupuesto: solo 1 de 37 fotogramas pasó de 16,6 ms."

```mermaid title="Tiempo por fotograma, debug contra release (ms)"
xychart-beta
  x-axis ["Media", "Mediana", "Máximo"]
  y-axis "ms" 0 --> 45
  bar "Debug" [27.6, 29.4, 39.5]
  bar "Release" [12.4, 14.2, 16.9]
```

@facts id=tus-numeros
| Debug · media / mediana / máximo | 27,6 ms / 29,4 ms / 39,5 ms |
| Release · media / mediana / máximo | 12,4 ms / 14,2 ms / 16,9 ms |
| Fotogramas sobre 16,6 ms · debug | 33 de 37 |
| Fotogramas sobre 16,6 ms · release | 1 de 37 |
| Cuánto mejora release | unas 2,2 veces más rápido |

Release mejoró solo unas 2,2 veces. Es mucho menos que las 10 veces de un cálculo puro. Eso es una pista de que no todo el tiempo depende del compilador.

@callout id=hipotesis level=open-question title="Hipótesis (todavía no probada)"
Los tiempos de release se juntan justo debajo de 16,6 ms. Quizá `buf.present()` espera el refresco de la pantalla (vsync), y esa espera no depende del compilador. Es una idea, no un hecho. En la lección 3 se prueba midiendo `draw` y `present` por separado.

## ¿Qué optimiza --release? {#optimiza}

- Mete el código de funciones pequeñas y closures dentro de quien las llama (inlining), como los iteradores y el `fold` de `render.rs`.
- Quita las revisiones de desbordamiento de enteros.
- Quita las revisiones de límites de arreglos cuando puede demostrar que no hacen falta.
- Deja los valores en los registros de la CPU, sin ir a la memoria cada vez.
- Procesa varios datos a la vez (vectorización, SIMD) en ciclos como `buf.fill`.

## ¿Qué cambiamos en el código? {#cambio}

Archivo `src/main.rs`, tres líneas nuevas.

@diff id=cambio-main caption="main.rs: use arriba; cronómetro alrededor de draw y present"
```diff
+ use std::time::Instant;
  ...
  let mut buf = r.surface.buffer_mut().unwrap();
+ let t = Instant::now();
  r.font.draw(&mut buf, size.width as usize, &self.grid);
  buf.present().unwrap();
+ eprintln!("frame; {:?}",t.elapsed());
```

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Por qué se mide con `--release` y no con debug?
- [ ] ¿Dónde aparece lo que imprime `eprintln!`, y por qué no en la ventana?
- [ ] ¿Qué devuelve `t.elapsed()` y con qué función de JS se parece?

## ¿Dónde sigo leyendo? {#enlaces}

- Cuánto tardan otras terminales: [Terminal latency](source:dluu).
- Presupuesto de un fotograma: [Rendering Performance](source:budget).

@callout id=siguiente level=note title="Siguiente paso"
Lección 3: encontrar qué parte de dibujar cuesta más, y conocer las referencias `&` y `&mut`.
