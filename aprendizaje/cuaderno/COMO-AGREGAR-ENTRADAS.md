# Cómo agregar una entrada nueva

1. Nombre: `000N-slug.html` (ejemplo: `0002-gpu-y-medir.html`), en esta carpeta.
2. Borrador: escribe `000N-slug.archify.md` (conclusión, 3 a 5 viñetas, paneles) en `fuentes/`. Copia la estructura de la última entrada de `fuentes/` (la 0002 trae `@metric`, gráfica mermaid y `@facts`).
3. Tipo: `node <archify>/bin/archify.mjs finalize explainer fuentes/000N-slug.archify.md <scratchpad>/000N-slug.html --json`. Genera la salida en el scratchpad (no en `cuaderno/`). Debe dar `pass`.
4. Copia solo el `.html` a `cuaderno/`; los archivos `.finalize*.json` y `.delivery.json` se quedan en el scratchpad.
5. Portada: en `index.html` (HTML simple, no archify) agrega una tarjeta nueva en "Entradas" (fecha, resumen de una línea y enlaces a la entrada, la lección y el registro) y actualiza "Dónde vamos".
6. Línea de tiempo: en `fuentes/linea-de-tiempo.json` (tipo `workflow`) agrega `"href": "000N-slug.html"` al nodo de la etapa. Si la etapa terminó, pásalo a tipo `backend` y mueve el nodo `frontend` ("Aquí") a la siguiente; si sigue en curso (varias sesiones), déjalo como `frontend` y no muevas "Aquí". En "Dónde vamos" de `index.html` escribe "en curso (lección N de la etapa)".
7. Regenera: `node <archify>/bin/archify.mjs finalize workflow fuentes/linea-de-tiempo.json linea-de-tiempo.html --quality showcase --json` con salida en el scratchpad y copia `linea-de-tiempo.html`. No lo llames `index.html`: ese es la portada.
8. Los enlaces a `../lessons/` y `../reference/` no se pueden hacer con archify (solo a `.html` de esta carpeta): ponlos en `index.html`, que sí admite enlaces reales.
9. Si `finalize` dice `evidence-path-conflict` (sobran archivos de una corrida anterior en el scratchpad), añade `--out-dir <scratchpad>/review-N` con un N nuevo. En el `.archify.md`, el `id` de `@workflow` no puede repetir el de un título `## ... {#id}`, y `@steps` apunta al `id` del `@workflow` en su columna de diagrama.
10. Los ids comparten un solo espacio: el `id` de `@workflow` tampoco puede repetir el de un `## ... {#id}` (ejemplo: `{#viaje}` y `@workflow id=viaje` falla; usa `flujo-viaje`). La columna de diagrama de `@steps` debe llevar el `id` del `@workflow`, no el del título.
11. Si la entrada usa `@diagram waterfall source=x.waterfall.json` (la 0004 lo hace), guarda ese json en `fuentes/` junto al borrador. Es una fuente, no un recibo: sin él la entrada no se puede regenerar. Los recibos (`.finalize*`, `.delivery`, `.browser-check`) siguen yendo al scratchpad.
12. En el paso 6, el `href` del nodo de la etapa apunta a la entrada más reciente de esa etapa.
13. Si `finalize` falla por texto chico (`composition/desktop-readability`): acorta las etiquetas de los nodos y quita las etiquetas de las flechas. Dos `@diagram` en el mismo `## panel` quedan estrechos: pon cada uno en su propio `##`. Los tipos de nodo de `@workflow` solo pueden ser `frontend`, `backend`, `database`, `cloud`, `security`, `messagebus` o `external` (no `emphasis`; ese vale solo en las flechas).
14. `finalize` no corre `browser-check` por defecto (sale `not-run`); si lo corres aparte, también la 0004 marca textos de 9,9 px. Es un aviso conocido, no un fallo de la entrada.
15. Al terminar, revisa que `cuaderno/` no tenga recibos (`ls cuaderno`) y que los enlaces a `../learning-records/000N-*.md` existan.
