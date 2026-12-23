# Sesión 5: el cronómetro cambió de lugar {#sesion-5}

Pasaste de softbuffer a wgpu y la latencia medida bajó de **17,0 a ~6,5 ms**. Pero **no es una comparación justa**: antes `present` bloqueaba hasta que la pantalla estaba lista y esa espera contaba. Ahora `present` solo encola y la espera pasa **después** de que el cronómetro se para. Fifo (6,6 ms) e Immediate (6,2 ms) casi empatan.

- Una parte de la mejora es real: el hilo principal ya no se bloquea en cada fotograma.
- Otra parte es medición: el cronómetro termina antes de que la pantalla muestre algo. La latencia real de ojo a luz es mayor.
- Un `enum` es un valor que es **una** de varias variantes (como una unión de TS). `PresentMode`, `Option` y `Result` son enums.
- Costo nuevo: `gpu` tarda 2 a 4 ms porque subes el fotograma completo cada vez (hasta ~17 MB).

@answer scope="Sesión 5 · 8 y 9 dic 2026 · etapa 2 de 6, en curso (lección 5) · rama etapa-2-wgpu"
@meta locale=es
@source wgpu title="PresentMode (docs de wgpu)" url=https://docs.rs/wgpu/latest/wgpu/enum.PresentMode.html
@source libro title="Definiendo un Enum (libro de Rust, cap. 6)" url=https://book.rustlang-es.org/ch06-00-enums.html
@source luu title="Terminal latency (Dan Luu)" url=https://danluu.com/term-latency/

## ¿Cuánto bajó la latencia? {#numeros}

```mermaid title="Latencia media de tecla según el cronómetro (ms)"
xychart-beta
  x-axis ["softbuffer", "wgpu Fifo", "wgpu Immediate"]
  y-axis "ms" 0 --> 20
  bar "Media" [17.0, 6.6, 6.2]
```

@callout id=no-justo level=warning title="Ojo: no es una comparación justa"
Los tres números salen del mismo cronómetro, pero el cronómetro ya no mide lo mismo. Con softbuffer incluía la espera a la pantalla. Con wgpu se para antes. No puedes decir «wgpu es 2,6 veces más rápido».

@facts id=tus-numeros
| softbuffer (sesión 4) | media 16,95 ms (8 teclas) |
| wgpu Fifo | media 6,61 ms · 16 teclas · de 4,16 a 8,80 |
| wgpu Immediate | media 6,23 ms · 12 teclas · de 2,68 a 7,70 |
| Fifo contra Immediate | casi iguales; no hay tearing visible; colores bien (azul marino) |
| Modos en tu Mac | `[Fifo, Immediate]` (no hay Mailbox) |
| acquire | casi siempre menos de 0,2 ms |

## ¿Dónde se para el cronómetro con softbuffer? {#cronometro}

La idea clave de hoy. Mismo viaje, pero el punto donde el cronómetro se para cambió de lugar.

@diagram waterfall id=antes source=antes-cronometro.waterfall.json title="Antes: present bloquea y la espera cuenta"

## Y con wgpu, ¿dónde se para? {#cronometro-despues}

@diagram waterfall id=despues source=despues-cronometro.waterfall.json title="Después: present encola y la espera queda fuera"

- **Antes**: tecla, `draw`, `present` (bloquea hasta el vsync), el cronómetro se para, y ya se ve.
- **Después**: tecla, `draw`, `write_texture`, `present` (solo encola), el cronómetro se para, **luego** esperas al vsync (hasta 16,6 ms en Fifo) y recién se ve.
- Lo real que ganaste: el hilo principal ya no queda bloqueado en cada fotograma.
- Para medir de verdad hace falta algo externo: un video en cámara lenta a 240 fps (de la tecla al cambio en pantalla).

## ¿Por dónde pasa un fotograma ahora? {#pipeline}

@workflow id=flujo-gpu title="De Vec<u32> a la pantalla (gpu.rs)"
| lane cpu | CPU |
| lane gpu | GPU |
| draw | draw · main.rs:90 | frontend | cpu |
| vec | Vec<u32> · gpu.rs:32 | backend | cpu |
| acquire | acquire · gpu.rs:130 | backend | gpu |
| write | write_texture · gpu.rs:142 | security | gpu |
| pass | render pass · gpu.rs:162 | backend | gpu |
| present | present · gpu.rs:165 | cloud | gpu |
| draw > vec | |
| vec > acquire | |
| acquire > write | |
| write > pass | |
| pass > present | |

## ¿Qué es un enum? {#enum}

| TypeScript | Rust | Qué significa |
| --- | --- | --- |
| `type Modo = 'fifo' \| 'immediate'` | `enum PresentMode { Fifo, Immediate, … }` | Un valor es **una** variante. Tu `modo_present()` usa `match` y `_` para «cualquier otro» → Fifo[](source:libro). |
| `T \| null` | `Option<T>`: `Some(v)` o `None` | Es un enum. Lo viste en la lección 4. |
| `{ ok: true, valor } \| { ok: false, error }` | `Result<T, E>`: `Ok(v)` o `Err(e)` | Es un enum. `std::env::var("PRESENT")` da `Err` si no existe; `unwrap_or_default()` lo vuelve `""`. |

Con un enum, `match` te obliga a cubrir todas las variantes. Con un `&str` hay infinitos casos y por eso necesitas `_`.

## ¿Qué costó? {#costo}

@callout id=nuevo-costo level=note title="Nuevo costo: subir el fotograma completo"
`gpu` ahora tarda 2 a 4 ms. Cada fotograma sube todo el `Vec<u32>` con `write_texture`, aunque solo cambió una letra. A 2560×1664 son ~17 MB por fotograma. Sale de 2560 × 1664 × 4 bytes. Antes ese costo estaba escondido dentro de `present`.

@callout id=spikes level=open-question title="Picos de acquire (inferencia, no probado)"
`acquire` casi siempre es menor de 0,2 ms, pero hubo picos de 13 a 15 ms (Fifo) y de 29 a 32 ms (Immediate), solo en fotogramas sin tecla. Probablemente pasó al mantener una tecla: la cola de 2 fotogramas se llena y `get_current_texture` espera. No lo hemos comprobado.

## Qué aprendimos {#aprendimos}

- La mejora de 17 a ~6,5 ms es parte real (hilo libre) y parte medición (el cronómetro se para antes).
- Fifo e Immediate dan casi lo mismo aquí: la espera al vsync está fuera del cronómetro, así que no se nota.
- `PresentMode`, `Option` y `Result` son enums: una variante entre varias, y `match` revisa que cubras todas.
- Subir el fotograma completo cuesta 2 a 4 ms; es el siguiente costo visible.

## ¿Qué repaso para no olvidar? {#repaso}

- [ ] ¿Por qué no puedes decir que wgpu es 2,6 veces más rápido que softbuffer?
- [ ] ¿Qué hace `_` en tu `match modo.as_str()` y por qué un enum no lo necesitaría?
- [ ] ¿Cómo medirías la latencia real, de ojo a pantalla, sin depender del cronómetro del programa?

@callout id=siguiente level=note title="Siguiente paso"
Medir con video en cámara lenta (240 fps) o subir solo las filas que cambiaron en vez del fotograma completo.
