# Notas de trabajo

Preferencias de la persona que aprende:

- Idioma: español simple, siempre. Frases cortas.
- Tiempo: 15 a 30 minutos por sesión. Una lección = un concepto.
- Nivel de Rust: ninguno. Nivel web: bueno (React, TypeScript, Node). Usar analogías con JavaScript.
- Diagramas: se hacen con la skill archify cuando cambia la arquitectura.
- La persona ejecuta `cargo run` ella misma. No lo ejecutes por ella; dile qué debería ver.
- Cargo está en `~/.cargo/bin` (puede que no esté en el PATH de todas las shells).
- Prioridad del proyecto: rendimiento y optimización.
- Cuaderno: quiere un cuaderno en `aprendizaje/cuaderno/`, hecho con la skill archify, con visuales educativos, interactivos y concisos. Después de cada sesión, agrega una entrada allí (ver `cuaderno/COMO-AGREGAR-ENTRADAS.md`, que otro agente está creando).

Plan del proyecto (`../`):

1. Terminal básica: hecha (renderer en CPU: winit, softbuffer, fontdue, portable-pty, vte; archivos `main.rs`, `input.rs`, `pty.rs`, `grid.rs`, `render.rs`).
2. GPU (wgpu) y medir velocidad.
3. Bloques de comandos (zsh, OSC 133).
4. Editor de entrada.
5. Paleta Cmd+P.
6. IA (API de Claude).

Archivos del espacio: `reference/mapa-de-la-terminal.html` (mapa general), `reference/glosario.html` (glosario). Todas las lecciones usan `assets/curso.css` y `assets/quiz.js`.
