# Terminal emulador en Rust (Warp-inspirado, rendimiento primero) Resources

> **Fuente principal para la primera lección** ("leer Rust por primera vez + cómo funciona un PTY"): el libro oficial de Rust en español (primera entrada de Knowledge). Para la parte de PTY, léelo junto con "The TTY demystified" (Knowledge, sección "Cómo funcionan las terminales").
> Nota: no hay un recurso serio y verificado "Rust para devs de JS/TS", así que no se incluye (ver Gaps).

## Knowledge

### Rust desde cero

- [Libro: "El Lenguaje de Programación Rust" (traducción al español de la comunidad RustLangES)](https://github.com/RustLangES/rust-book-es) — sitio: https://book.rustlang-es.org
  Traducción del libro oficial, mantenida (último cambio nov 2026). Use for: aprender Rust desde cero en español; propiedad (ownership), préstamos, structs, enums, errores. (El sitio bloquea descargas automáticas, el repo sí abre; es el homepage que declara el repo.)
- [Libro: "The Rust Programming Language" (oficial, inglés)](https://doc.rust-lang.org/book/)
  El libro original, siempre al día. Use for: cuando la traducción vaya atrasada o quieras el texto de referencia exacto.
- [Rustlings (oficial)](https://github.com/rust-lang/rustlings)
  Ejercicios pequeños que corriges en tu editor. Use for: practicar la sintaxis y los errores del compilador mientras lees el libro.
- [Rust by Example (oficial, hay versión en español)](https://doc.rust-lang.org/rust-by-example/es/index.html)
  Ejemplos de código cortos y ejecutables. Use for: ver rápido cómo se escribe algo (traits, closures, iteradores) sin leer teoría larga.
- [Libro: "Referencias y préstamos" (cap. 4.2), traducción RustLangES](https://github.com/RustLangES/rust-book-es/blob/main/src/ch04-02-references-and-borrowing.md) y [versión oficial en inglés](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html)
  Qué son `&` y `&mut`, y la regla de una `&mut` o varias `&`. Verificado: ambos enlaces abren (HTTP 200) y el texto en español contiene la regla. Use for: la lección 3 (préstamos en `draw`).
- [Libro: "Enums" cap. 6.1 (sección sobre `Option`) y "`if let`" cap. 6.3, traducción RustLangES](https://github.com/RustLangES/rust-book-es/blob/main/src/ch06-01-defining-an-enum.md) y [6.3](https://github.com/RustLangES/rust-book-es/blob/main/src/ch06-03-if-let.md); oficiales en inglés: [6.1](https://doc.rust-lang.org/book/ch06-01-defining-an-enum.html), [6.3](https://doc.rust-lang.org/book/ch06-03-if-let.html)
  Qué es `Option<T>` (`Some`/`None`, Rust no tiene null) y `if let` como atajo de un `match` de un caso. Verificado: los cuatro enlaces abren (HTTP 200) y el texto en español contiene la sección de `Option` y la de `if let`. Use for: la lección 4.
- [Docs: `Option` en la biblioteca estándar, método `take`](https://doc.rust-lang.org/std/option/enum.Option.html#method.take)
  `take` saca el valor de la `Option` y deja `None`. Verificado: la página abre (HTTP 200) y dice "Takes the value out of the option, leaving a None in its place". Use for: usar un valor una sola vez.

### Cómo funcionan las terminales

- [Artículo: "The TTY demystified" por Linus Åkesson](https://www.linusakesson.net/programming/tty/)
  Explica TTY, PTY, disciplina de línea, procesos y señales. Use for: entender qué hace el pseudo-terminal que vamos a abrir con portable-pty.
- [Referencia: "A parser for DEC's ANSI-compatible video terminals" por Paul Williams (vt100.net)](https://vt100.net/emu/dec_ansi_parser)
  El diagrama de estados que usan casi todos los emuladores para leer secuencias de escape. Use for: entender por dentro el crate `vte` y escribir el parser.
- [Referencia: "XTerm Control Sequences" (invisible-island.net, Thomas Dickey)](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
  Lista completa de secuencias CSI/OSC/DCS. Use for: buscar qué significa cada secuencia (colores, cursor, título, modo alterno).
- [Docs: Ghostty, "About" y documentación de secuencias VT](https://ghostty.org/docs/vt)
  Docs de un emulador moderno hecho para rendimiento, con qué secuencias soporta. Use for: comparar cómo otro emulador real organiza y documenta su soporte VT.
- [Repositorio: Alacritty](https://github.com/alacritty/alacritty)
  Emulador en Rust, enfocado en velocidad, con código y README abiertos. Use for: leer código real de un terminal Rust (no es un blog de arquitectura, es el código).

### Los crates que usamos

- [docs.rs: winit](https://docs.rs/winit/latest/winit/)
  Crear ventanas y recibir teclado/ratón. Use for: la ventana y el bucle de eventos.
- [docs.rs: softbuffer](https://docs.rs/softbuffer/latest/softbuffer/)
  Dibujar píxeles en CPU en una ventana de winit. Use for: la primera etapa de render, antes de la GPU.
- [docs.rs: fontdue](https://docs.rs/fontdue/latest/fontdue/)
  Convierte letras de una fuente en mapas de bits. Use for: rasterizar glifos.
- [docs.rs: portable-pty](https://docs.rs/portable-pty/latest/portable_pty/)
  Abre un PTY y lanza el shell en macOS, Linux y Windows. Use for: conectar la terminal con zsh/bash.
- [docs.rs: vte](https://docs.rs/vte/latest/vte/)
  Parser de secuencias de escape basado en el diagrama de Paul Williams. Use for: leer la salida del shell y convertirla en acciones (imprimir, mover cursor, color).

### Medir rendimiento

- [Artículo: "Terminal latency" por Dan Luu](https://danluu.com/term-latency/)
  Mide la latencia de teclado a pantalla en varias terminales y concluye que la mayoría tiene latencia suficiente para empeorar la experiencia. Use for: saber qué medir en una terminal y con qué compararse. (La página no muestra fecha.) Verificado en la lección 4: mide "desde la pulsación hasta una captura interna de pantalla" (no incluye el scan-out), en una Mac de 2014 con macOS 10.12; mediana en reposo ≈ 6 ms (Terminal.app) a ≈ 44 ms (iTerm2).
- [Guía: "Rendering Performance" (web.dev)](https://web.dev/articles/rendering-performance)
  Explica que a 60 Hz hay 16,66 ms por fotograma, y unos 10 ms reales tras la sobrecarga del navegador. Use for: el presupuesto de tiempo de un fotograma.
- [Docs: std::time::Instant](https://doc.rust-lang.org/std/time/struct.Instant.html)
  Reloj monótono para medir cuánto tarda algo (`now`, `elapsed`). Use for: cronometrar código en Rust.
- [Docs: macro eprintln!](https://doc.rust-lang.org/std/macro.eprintln.html)
  Imprime en stderr; se recomienda para mensajes de diagnóstico. Use for: mostrar tiempos sin mezclarlos con la salida normal.
- [Libro: "Hola, Cargo" (oficial), sección "Building for Release"](https://doc.rust-lang.org/book/ch01-03-hello-cargo.html) y [Macros (cap. 20.5)](https://doc.rust-lang.org/book/ch20-05-macros.html), [use (cap. 7.4)](https://doc.rust-lang.org/book/ch07-04-bringing-paths-into-scope-with-the-use-keyword.html)
  `--release` optimiza el programa y compila más lento; qué es una macro; atajos con `use`. Use for: debug contra release y la sintaxis de la lección 2.

### GPU (etapas posteriores)

- [Libro: "Learn Wgpu" por sotrh](https://sotrh.github.io/learn-wgpu/)
  Tutorial paso a paso de wgpu en Rust. Use for: pasar del render en CPU a la GPU. Verificado: abre (HTTP 200).
- [Docs: wgpu (docs.rs)](https://docs.rs/wgpu/latest/wgpu/) y [sitio oficial](https://wgpu.rs/)
  Referencia de la API. Use for: detalles de pipelines, buffers y texturas cuando el tutorial no baste.
- [Docs: `PresentMode` en wgpu 31.0.1 (la versión de tu Cargo.lock)](https://docs.rs/wgpu/31.0.1/wgpu/enum.PresentMode.html) y [`SurfaceCapabilities`](https://docs.rs/wgpu/31.0.1/wgpu/struct.SurfaceCapabilities.html)
  Define `Fifo` (cola, sin tearing, `get_current_texture()` se bloquea hasta que haya hueco; por defecto), `Immediate` (sin cola, puede haber tearing), `Mailbox` (cola de un frame; solo DX12/Win10, NVidia en Vulkan, Wayland) y los modos `Auto*`. Verificado: la página abre (HTTP 200) y esos textos están en ella. Use for: la lección 5.
- [Libro: "Match" (cap. 6.2) y "Result" (cap. 9.2), traducción RustLangES](https://github.com/RustLangES/rust-book-es/blob/main/src/ch06-02-match.md) y [9.2](https://github.com/RustLangES/rust-book-es/blob/main/src/ch09-02-recoverable-errors-with-result.md); oficiales en inglés: [6.1](https://doc.rust-lang.org/book/ch06-01-defining-an-enum.html), [9.2](https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html)
  Enums (6.1: "un valor es uno de un conjunto de posibles valores"), `match` sobre enums y `Result<T, E>` con `Ok`/`Err`. Verificado: los seis enlaces abren (HTTP 200). Use for: la lección 5.
- [Docs: `std::env::var`](https://doc.rust-lang.org/std/env/fn.var.html), [`Result::unwrap_or_default`](https://doc.rust-lang.org/std/result/enum.Result.html#method.unwrap_or_default), [`String::as_str`](https://doc.rust-lang.org/std/string/struct.String.html#method.as_str)
  `env::var` devuelve `Err(NotPresent)` si la variable no existe; `unwrap_or_default` da el valor o el por defecto. Verificado: HTTP 200. Use for: la lección 5.
- [Docs: `git status`](https://git-scm.com/docs/git-status) y [`git diff`](https://git-scm.com/docs/git-diff)
  Leer qué cambió (`--stat` resume por archivo). Verificado: HTTP 200. Use for: la lección 5, leer lo que cambió Claude.

### Funciones tipo Warp

- [Blog: "How Warp Works" (equipo de Warp)](https://www.warp.dev/blog/how-warp-works)
  Por qué Warp usa Rust y dibuja directo en GPU, con números de rendimiento. Use for: el diseño general de una terminal rápida y moderna.
- [Blog: "Adventures in Text Rendering: Kerning and Glyph Atlases" (Warp)](https://www.warp.dev/blog/adventures-text-rendering-kerning-glyph-atlases)
  Cómo se pasa de fuente a píxeles y por qué se usa un atlas de glifos. Use for: la etapa de GPU y el rendimiento del texto.
- [Propuesta: "Semantic Prompts" (OSC 133) por Per Bothner, freedesktop.org](https://gitlab.freedesktop.org/Per_Bothner/specifications/blob/master/proposals/semantic-prompts.md)
  Define las marcas A/B/C/D que dicen dónde empieza el prompt, el comando y su salida. Use for: construir "bloques" de comando como Warp.
- [Docs: Shell Integration de WezTerm](https://wezterm.org/shell-integration.html) y [de Ghostty](https://ghostty.org/docs/features/shell-integration)
  Cómo dos terminales reales activan y usan OSC 133 desde zsh/bash. Use for: ver el lado del shell (scripts que emiten las marcas).

## Wisdom (Communities)

- [RustLang en Español (Discord)](https://discord.com/servers/rustlang-en-espanol-778674594856960012) y [organización RustLangES en GitHub](https://github.com/RustLangES)
  Comunidad hispanohablante que mantiene la traducción del libro. Use for: dudas de Rust en español, revisar tu forma de escribir Rust.
- [Rust Users Forum](https://users.rust-lang.org/)
  Foro oficial, bien moderado, con gente muy paciente con principiantes. Use for: errores del compilador que no entiendes, preguntas de "¿es idiomático?".
- [Zulip oficial de Rust](https://rust-lang.zulipchat.com/)
  Hoy es el chat oficial; el Discord oficial se cerró y quedó solo lectura ([aviso en Rust Forge](https://forge.rust-lang.org/platforms/discord.html)). Use for: preguntas en tiempo real y hablar con gente del proyecto.
- [Rust Programming Language Community (Discord no oficial, grande)](https://discord.com/servers/rust-programming-language-community-273534239310479360)
  Servidor de usuarios con canales por tema. Use for: ayuda rápida en inglés sobre async, GUI, gráficos.
- [Ghostty en GitHub Discussions](https://github.com/ghostty-org/ghostty/discussions)
  Donde los autores y usuarios de un emulador moderno hablan de rendimiento y compatibilidad. Use for: preguntas de terminales (secuencias, fuentes, render).
- r/rust (Reddit), https://www.reddit.com/r/rust/
  Subreddit principal de Rust. No se pudo abrir con herramienta automática (bloqueo 403), así que no está verificado desde aquí. Use for: novedades y debates; confírmalo tú.

## Gaps

- Rust pensado para devs de JS/TS: no encontré un recurso de confianza verificado. Por ahora, el libro + Rustlings cubren esto.
- Un post de Warp sobre "bloques" o el editor de entrada: no existe (o no lo encontré) en su blog; se cubre con OSC 133 y los docs de WezTerm/Ghostty.
- Blog de arquitectura de Alacritty/Ghostty: solo hay código y docs, no artículos de diseño.
- Comunidad en español enfocada en terminales/gráficos: no encontré ninguna.
