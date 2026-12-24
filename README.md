# terminal

Emulador de terminal mínimo en Rust, hecho para aprender (etapa 2: dibujo en CPU, presentado con wgpu).

## Cómo correrlo

    cargo run

Abre una ventana con zsh (`$SHELL`). Funcionan `ls`, `echo`, colores básicos, Backspace, Enter y las flechas.

## Módulos

- `main.rs`: ventana (winit), bucle de eventos, y une todo lo demás.
- `pty.rs`: lanza el shell en un pseudo-terminal, lee su salida en un hilo y escribe lo que tecleas.
- `grid.rs`: la grilla de celdas con cursor, e interpreta las secuencias de escape (usa `vte` solo como parser). Tiene los tests.
- `render.rs`: carga la fuente Menlo (fontdue) y dibuja la grilla en un buffer de píxeles (en CPU).
- `gpu.rs`: sube ese buffer a una textura con wgpu y lo muestra en pantalla; aquí se elige el modo de presentar (`modo_present`).
- `input.rs`: convierte teclas de winit en los bytes que espera el shell.

## Tests

    cargo test

## Configuración

Archivo opcional `~/.config/terminal/config` (`clave = valor`, `#` comentarios; claves desconocidas se ignoran):

    # font_size = 16
    # font_path = /System/Library/Fonts/Menlo.ttc
    # font_index = 0          # para archivos .ttc
    # shell = /bin/zsh        # por defecto $SHELL
    # cursor_blink = true
    # padding = 8             # margen en px lógicos alrededor de la grilla
    # background = #1e1e1e    # tema: fondo
    # foreground = #d4d4d4    # tema: texto

Atajos de fuente: Cmd+= / Cmd++ más grande, Cmd+- más pequeña, Cmd+0 tamaño del config (8–48 pt).

## Bloques de comandos

zsh se integra solo (ZDOTDIR apunta a `shell/zsh/.zshenv`, que carga tus archivos de siempre y agrega marcas OSC 133). Para desactivarlo: `TERMINAL_NO_INTEGRATION=1`.

- Barra a la izquierda de cada bloque: verde = salió bien, roja = falló, gris = corriendo.
- `Cmd+↑` / `Cmd+↓`: saltar al prompt anterior / siguiente.
- Clic en la barra o `Cmd+clic` en un bloque: selecciona su salida.
- `Cmd+Shift+C`: copia la salida del último comando.

## Pestañas

- `Cmd+T`: pestaña nueva · `Cmd+W`: cierra el panel con foco (la pestaña si era el único; la app si era la última).
- `Cmd+1…8`: ir a la pestaña N · `Cmd+9`: la última · `Cmd+Shift+]` / `Cmd+Shift+[` o `Ctrl+Tab` / `Ctrl+Shift+Tab`: siguiente / anterior.
- La barra aparece con 2+ pestañas. Clic: selecciona · `×`: cierra · clic central: cierra · doble clic en el hueco: pestaña nueva.
- Las pestañas nuevas abren en tu carpeta de inicio (todavía no heredan la carpeta actual).

## Edición y paleta

- `Cmd+←/→`: inicio/fin de línea · `Option+←/→`: palabra · `Cmd+Backspace`: borrar hasta el inicio · clic en el comando: mueve el cursor ahí.
- `Cmd+P`: paleta (acciones, comandos de la sesión y `~/.zsh_history`). `Enter` escribe el comando sin correrlo, `Cmd+Enter` lo corre, `Esc` cierra.

## Divisiones

- `Cmd+D`: dividir a la derecha · `Cmd+Shift+D`: dividir abajo (el panel nuevo toma el foco y abre un shell).
- `Cmd+Option+←/→/↑/↓`: mover el foco al panel vecino · `Cmd+Shift+Enter`: ampliar / restaurar el panel con foco.
- Arrastra la línea entre paneles con el mouse para cambiar su tamaño (se resalta al pasar el mouse).
- Paleta (`Cmd+P`): "Split right", "Split down", "Focus next pane", "Zoom pane", "Close pane".

## IA

- `Cmd+I` (o paleta → "Ask AI…"): panel abajo; escribe lo que quieres hacer y `Enter` pide un comando.
- `Cmd+Shift+E` (o paleta → "Explain last command"): explica el último comando (o propone un arreglo) y se envía al abrir.
- Con un comando sugerido: `Enter` lo escribe en el prompt sin correrlo · `Cmd+Enter` lo escribe y lo corre · `Esc` cierra y cancela · `Cmd+C` copia la respuesta · `↑/↓` o rueda: scroll.
- Qué se envía (solo cuando lo pides, nunca antes): tu pregunta, la carpeta actual, el shell, el último comando terminado y el final (hasta 4000 caracteres) de su salida con su código de salida.
- Credenciales (una de estas): `ant auth login`, la variable `ANTHROPIC_API_KEY`, o una clave en el llavero:

      security add-generic-password -s terminal-claude -a api -w

