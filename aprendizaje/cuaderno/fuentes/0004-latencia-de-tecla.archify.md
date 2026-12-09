# Sesión 4: la espera está en present, no en el shell {#sesion-4}

Mediste cuánto tarda una tecla en verse y saliste con **17,0 ms de media (8 teclas, release)**. De esos, **13,2 ms (78 %) se van esperando en `present`**. El viaje por el shell dura solo ~1,1 ms.

- Latencia media 16,95 ms, mediana 17,81, mínimo 7,60, máximo 20,42: casi un fotograma entero (16,6 ms).
- `Option<T>` es `Some(valor)` o `None`, como `T | null`, pero Rust te obliga a revisar el `None`.
- `if let Some(x)` es un `match` de un solo caso, y `.take()` saca el valor y deja `None`: cada tecla se mide una sola vez.
- El viaje por el shell es diminuto, así que arreglar `present` es **la** palanca.

@answer scope="Sesión 4 · 8 dic 2026 · etapa 2 de 6, en curso (lección 4) · 8 teclas en release"
@meta locale=es
@source luu title="Terminal latency (Dan Luu)" url=https://danluu.com/term-latency/
@source libro title="Option, if let y match (libro de Rust, cap. 6)" url=https://book.rustlang-es.org/ch06-00-enums.html
@source budget title="Rendering Performance (web.dev)" url=https://web.dev/articles/rendering-performance

## ¿En qué se va el tiempo de una tecla? {#anatomia}

@metric id=lat label="Latencia de tecla: media" value=17.0 limit=16.6 unit=ms note="Casi un fotograma entero a 60 Hz[](source:budget)."

@metric id=shell label="Shell (tecla, PTY, zsh, parser): media" value=1.1 limit=16.6 unit=ms note="Rango de 0,7 a 1,9 ms."

@metric id=present label="present: media" value=13.2 limit=16.6 unit=ms note="78 % de la latencia."

@diagram waterfall id=cascada source=latencia-tecla.waterfall.json title="Anatomía de una tecla (medias, ms)"

@facts id=tus-numeros
| Latencia · media / mediana | 16,95 ms / 17,81 ms |
| Latencia · mínimo / máximo | 7,60 ms / 20,42 ms |
| draw · media | 2,65 ms |
| present · media | 13,21 ms |
| Resto (tecla → PTY → zsh → hilo lector → parser) | ~1,1 ms (0,7 a 1,9) |
| La tecla más rápida (7,6 ms) | present de solo 6,2 ms |

La medición **para al final de `present`**: no incluye que la pantalla pinte los píxeles (scan-out). Tu número es un mínimo.

## ¿Por qué camino va una tecla? {#viaje}

@workflow id=flujo-viaje title="De la pulsación a la línea «latencia tecla»"
| lane entrada | Entrada |
| lane shell | Shell |
| lane dibujo | Dibujo |
| key | KeyboardInput · main.rs:78 | frontend | entrada |
| bytes | key_bytes · input.rs:5 | backend | entrada |
| write | pty.write · pty.rs:38 | backend | entrada |
| zsh | zsh devuelve la letra (eco) | external | shell |
| lector | Hilo lector · pty.rs:26 | backend | shell |
| user | user_event · main.rs:58 | backend | shell |
| grid | parser → grid.rs print | backend | shell |
| redraw | RedrawRequested · main.rs:84 | frontend | dibujo |
| draw | font.draw · render.rs:24 | backend | dibujo |
| present | buf.present() · main.rs:94 | security | dibujo |
| print | eprintln! latencia · main.rs:96 | frontend | dibujo |
| key > bytes | |
| bytes > write | |
| write > zsh | bytes al PTY | emphasis |
| zsh > lector | |
| lector > user | send_event |
| user > grid | |
| grid > redraw | request_redraw |
| redraw > draw | |
| draw > present | |
| present > print | take() |

@steps id=pasos-viaje
| v1 | Llega la tecla | `main.rs` línea 80: `self.tecla = Some(Instant::now())`. El reloj arranca **antes** de escribir al PTY. | flujo-viaje | key |
| v2 | A bytes y al PTY | `input.rs` línea 5 la convierte en bytes; `pty.rs` línea 38 los escribe. | flujo-viaje | write |
| v3 | zsh y el hilo lector | zsh devuelve la letra; el hilo de `pty.rs:26` la manda con `send_event`. | flujo-viaje | lector |
| v4 | user_event | `main.rs` línea 58: el parser actualiza la grilla y pide redibujar. | flujo-viaje | user |
| v5 | RedrawRequested | Línea 84: `draw` (2,65 ms) y luego `present`. | flujo-viaje | draw |
| v6 | present | Línea 94: aquí esperas ~13 ms. | flujo-viaje | present |
| v7 | Se imprime | Líneas 96 a 98: `take()` saca la hora y deja `None`; se imprime `latencia tecla`. | flujo-viaje | print |

## ¿Qué es Option? {#option}

| TypeScript | Rust | Qué significa |
| --- | --- | --- |
| `let t: number \| null = null` | `tecla: Option<Instant>` (`None`) | «Todavía no hay tecla». Rust no tiene `null`. |
| `if (x !== null) { … }` | `if let Some(x) = valor { … }` | Corre solo si hay valor. Es un `match` de un solo caso[](source:libro). |
| `const t0 = t; t = null;` | `self.tecla.take()` | Saca el valor y deja `None`: así cada tecla se mide una vez. |

La diferencia clave: en TypeScript puedes olvidar el `if` y fallar al ejecutar. En Rust el compilador no te deja usar el valor sin revisar el `None`.

## ¿Y las demás terminales? {#referencia}

@callout id=luu level=warning title="Referencia, no ranking"
Dan Luu midió Terminal.app en ~6 ms e iTerm2 en ~44 ms[](source:luu). Era una Mac de 2014, en reposo, con otro método y también sin scan-out. Sirve de escala, no para decir quién gana.

## Qué aprendimos {#aprendimos}

- Una tecla tarda unos 17 ms: casi un fotograma entero.
- El shell casi no cuesta (~1 ms). Lo que sientes es esperar en `present` (78 %).
- `Option` te obliga a manejar el «no hay valor»; `if let` y `.take()` lo hacen corto y seguro.
- La tecla más rápida (7,6 ms) tuvo `present` de 6,2 ms: cuando `present` espera menos, todo baja.

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Qué dos valores puede tener una `Option<Instant>` y en qué se parece a `T | null`?
- [ ] ¿Qué hace `.take()` y por qué evita medir la misma tecla dos veces?
- [ ] Si el shell tarda 1 ms y `present` 13 ms, ¿qué conviene arreglar primero? ¿Por qué?

@callout id=siguiente level=note title="Siguiente paso"
Lección 5: atacar la espera de `present` (redibujar solo cuando haga falta y no bloquear; luego modos de `present` en wgpu, Fifo contra Mailbox), medido con la misma línea de latencia.
