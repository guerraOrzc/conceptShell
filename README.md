# terminal

Emulador de terminal mínimo en Rust, hecho para aprender (etapa 1: dibujo en CPU).

## Cómo correrlo

    cargo run

Abre una ventana con zsh (`$SHELL`). Funcionan `ls`, `echo`, colores básicos, Backspace, Enter y las flechas.

## Módulos

- `main.rs`: ventana (winit), bucle de eventos, y une todo lo demás.
- `pty.rs`: lanza el shell en un pseudo-terminal, lee su salida en un hilo y escribe lo que tecleas.
- `grid.rs`: la grilla de celdas con cursor, e interpreta las secuencias de escape (usa `vte` solo como parser). Tiene los tests.
- `render.rs`: carga la fuente Menlo (fontdue) y dibuja la grilla en el buffer de píxeles (softbuffer).
- `input.rs`: convierte teclas de winit en los bytes que espera el shell.

## Tests

    cargo test
