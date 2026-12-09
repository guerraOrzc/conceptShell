# Sesión 1: una terminal que ya funciona, y tu primer cambio en Rust {#sesion-1}

Ya tienes una terminal básica en Rust: **una tecla viaja por 5 archivos y vuelve como píxeles**. Hoy la leíste y cambiaste un color.

- Etapa 1 hecha: ventana, shell zsh, parser y dibujo en CPU.
- Leíste 5 piezas de Rust (`fn`, `let`/`let mut`, `const`, `struct`, `match`) y las comparaste con JS.
- Cambiaste `BG` en `src/grid.rs` y viste el resultado con `cargo run`.
- Si `cargo` no se encuentra, escribe `. "$HOME/.cargo/env"` en esa shell.

@answer scope="Sesión 1 · 2–7 dic 2026 · etapa 1 de 6"
@meta locale=es
@source libro title="El Lenguaje de Programación Rust (en español)" url=https://github.com/RustLangES/rust-book-es
@source tty title="The TTY demystified (Linus Åkesson)" url=https://www.linusakesson.net/programming/tty/

## ¿Cómo viaja una tecla hasta la pantalla? {#flujo}

@workflow id=flujo-tecla title="Etapa 1: de la tecla a los píxeles"
| lane ida | 1. Tu tecla viaja |
| lane shell | 2. El shell responde |
| lane dibujo | 3. Se dibuja |
| tecla | Tecla · main.rs | frontend | ida |
| input | input.rs | backend | ida |
| pty | pty.rs | backend | ida |
| zsh | zsh | external | shell |
| lector | pty.rs · hilo | backend | shell |
| parser | vte | backend | shell |
| grid | grid.rs | database | dibujo |
| render | render.rs | backend | dibujo |
| pantalla | Ventana | frontend | dibujo |
| tecla > input | tecla | emphasis |
| input > pty | bytes | emphasis |
| pty > zsh | write | emphasis |
| zsh > lector | salida | emphasis |
| lector > parser | bytes | emphasis |
| parser > grid | acciones | emphasis |
| grid > render | celdas | emphasis |
| render > pantalla | píxeles | emphasis |

@steps id=pasos-flujo
| s1 | Tecla | winit avisa a `main.rs` con `KeyboardInput`. | flujo-tecla | tecla |
| s2 | input.rs | `key_bytes` convierte la tecla en bytes (Enter = `\r`, Ctrl+C = 3). | flujo-tecla | input |
| s3 | pty.rs | `write` manda los bytes al PTY, el canal hacia el shell. | flujo-tecla | pty |
| s4 | zsh | El shell ejecuta y responde con texto y códigos de escape. | flujo-tecla | zsh |
| s5 | Hilo lector | Un hilo aparte lee el PTY, porque leer bloquea; así la ventana no se congela. | flujo-tecla | lector |
| s6 | vte | `parser.advance` separa texto normal de códigos (mover cursor, color). | flujo-tecla | parser |
| s7 | grid.rs | Guarda caracteres, colores y cursor en una tabla de celdas. | flujo-tecla | grid |
| s8 | render.rs | `draw` pinta cada celda con glifos de fontdue, en CPU. | flujo-tecla | render |
| s9 | Ventana | softbuffer muestra el buffer de píxeles. | flujo-tecla | pantalla |

## ¿Qué cambia entre Rust y JavaScript? {#rust-vs-js}

| Concepto | Rust (tu código) | JS / TS |
| --- | --- | --- |
| `fn` | `pub fn key_bytes(ev: &KeyEvent) -> Option<Vec<u8>>` | `function keyBytes(ev): number[] \| null` |
| `let` / `let mut` | `let x` no cambia; `let mut y` sí | `const x`; `let y` |
| `const` | `pub const BG: u32 = 0x29140E;` | `export const BG: number` |
| `struct` | `struct Cell { ch: char, fg: u32, bg: u32 }` | `interface Cell { ch; fg; bg }` |
| `match` | Debe cubrir todos los casos; `_` = el resto | `switch` con `default` |

## ¿Qué cambiamos? {#cambio}

Archivo `src/grid.rs`, línea 4. Un solo número.

@diff id=cambio-bg caption="BG: color de fondo en formato 0xRRGGBB"
```diff
- pub const BG: u32 = 0x1e1e1e;
+ pub const BG: u32 = 0x29140E;
```

@callout id=nota-color level=open-question title="Comprueba el color"
Los colores van como `0xRRGGBB`, igual que `#RRGGBB` en CSS.
Con ese orden, `0x29140E` sale marrón muy oscuro; un azul marino sería `0x0E1429`.
Si tu ventana es azul, quédate con lo que ves y usa la ventana como prueba.

## ¿Por qué decidimos así? {#decisiones}

| Decisión | Por qué |
| --- | --- |
| Rust desde cero | Rendimiento primero: sin runtime pesado. |
| Dibujar con CPU primero | Es más simple para aprender; la GPU llega en la etapa 2. |
| `vte` solo para leer códigos | Es un parser probado; la cuadrícula y el dibujo son tuyos. |
| Hilo lector en `pty.rs` | Leer bloquea y no queremos congelar la ventana. |
| 6 etapas | Cada una deja una terminal que funciona. |

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Qué hace `input.rs` con la tecla Enter y por qué lo necesita el shell?
- [ ] ¿Por qué `pty.rs` lee en un hilo aparte?
- [ ] ¿Qué diferencia hay entre `let` y `let mut`?
- [ ] ¿Qué guarda cada celda de `grid.rs`?

## ¿Dónde sigo leyendo? {#enlaces}

- Libro de Rust en español: [El Lenguaje de Programación Rust](source:libro).
- Cómo funcionan PTY y terminales: [The TTY demystified](source:tty).
- Archivos del proyecto, en `aprendizaje/`: `lessons/0001-tu-primer-cambio-en-rust.html`, `reference/glosario.html`, `reference/rust-basico.html`, `reference/mapa-de-la-terminal.html`.

@callout id=siguiente level=note title="Siguiente paso"
Lección 2, etapa 2: pasar del dibujo en CPU a la GPU (wgpu) y medir la velocidad con números reales.
