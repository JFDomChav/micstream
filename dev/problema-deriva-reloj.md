# Deriva del reloj — los dos relojes no corren igual

> El micrófono del celular produce muestras a un ritmo gobernado por su propio
> cristal. El PC las reproduce a un ritmo gobernado por **otro** cristal distinto.
> Aunque ambos fueran perfectos, no coinciden exactamente. En una sesión larga esa
> diferencia se acumula y el búfer del receptor se vacía o se llena solo.

---

## Qué es

La cadena de audio tiene **dos relojes independientes** en los extremos:

```
AudioRecord del celular  ──── red ────  WASAPI / VB-Cable del PC
        reloj A                            reloj B
```

El receptor consume audio a ritmo de B y lo recibe a ritmo de A. Si A va más
rápido, los paquetes llegan más rápido de lo que el PC los reproduce y la latencia
crece sin parar. Si A va más lento, al revés: el búfer se vacía y aparecen
underruns.

No es un fallo: es física. Los cristales de ambos dispositivos tienen una
tolerancia de frecuencia, típicamente de **±20 a ±50 ppm** (partes por millón,
una milésima de tanto por ciento). Nada más.

Y es acumulativo:

| Deriva | Por minuto | Por hora |
|---|---|---|
| 20 ppm | 1.2 ms | 72 ms |
| 50 ppm | 3 ms | 180 ms |
| 100 ppm | 6 ms | 360 ms |
| 1000 ppm | 60 ms | 3600 ms |

Con 50 ppm y un colchón de 25 ms, el búfer **se agota en unos 8 minutos**. Por eso
una sesión puede sonar perfecta durante cinco minutos y al cabo de diez empezar a
dar cortes, sin que nada haya cambiado.

**Esto es exactamente lo que mata al preset `musica`**, cuyo paquete de 5 ms
deja un colchón de solo 15-25 ms en el receptor.

---

## Los dos síntomas opuestos

### El emisor va más rápido → crece la latencia

El jitter buffer se llena. El receptor lo detecta y aplica latencia: el audio se
reproduce cada vez más tarde respecto a lo que pasa en el mundo real. Al llegar
a `OUTPUT_BUFFER_MAX_MS = 40` ms (`pipeline.py:64`), el búfer de salida se recorta
a la fuerza y se cuenta un `latency_resets`.

El oyente oye el audio correct pero con retraso creciente, hasta que de golpe
salta hacia atrás. Es el síntoma "`latencia ms` sube y baja".

### El emisor va más lento → underruns

El jitter buffer se vacía. Cuando el callback de audio pide muestras y no hay, el
dispositivo de salida reproduce **silencio** y se cuenta un underrun. Es el
síntoma "se corta cada tanto".

Cada underrun hace además que el colchón adaptativo **crezca** (`pipeline.py:364`,
`_grow_fill`), lo que alarga la latencia. Los dos síntomas se alternan.

---

## Qué hace el receptor para corregirlo

### 1. Detección por alimentación — calculada pero no usada

De la tasa de llegada de paquetes se puede estimar la deriva directamente:

```python
ff = (nominal - self._recv_ewma) / nominal * 1_000_000.0   # pipeline.py:393
self._recv_ppm = int(round(ff))                           # diagnóstico
```

Es la medición más directa. Y sin embargo está **excluida del control**, y el
código lo explica (`pipeline.py:421-423`): el ruido de la estimación —una ráfaga,
un reordenamiento, un paquete perdido— producía picos de velocidad que se oían.

Se conserva como **diagnóstico**: `drift ppm` sirve para saber cuánto deriva,
aunque no se use para corregir.

### 2. Corrección real: realimentación del nivel del búfer

Lo que sí manda es un controlador clásico sobre la cantidad de audio acumulado,
con tres capas de filtrado para que no reaccione al ruido:

| Elemento | Valor | Para qué |
|---|---|---|
| `LEVEL_ALPHA` | 0.15 | Media móvil del tamaño del búfer; ignora oscilación de un paquete. |
| `DRIFT_DEAD_ZONE` | 1.0 paquetes | Zona muerta: no hace nada por menos de un paquete de desviación. |
| `DEFAULT_TUNE_STEP` | 25 ppm | Ganancia proporcional por paquete de error. |
| `_i_gain` | 5 | Integrador lento, que absorbe el error permanente. |
| `MAX_SPEED_PPM` | 1000 | Tope de corrección: 0.1 %, unos **1.7 cents**. Inaudible. |
| `MAX_TUNE_DELTA_PPM` | 20 ppm | Máximo cambio por ajuste (cada 0.5 s), para que no haya saltos. |

La velocidad se aplica en `pull()`, dentro del callback de audio, y **no** desde
el hilo que recibe paquetes: ajustar el remuestreador desde dos hilos a la vez
produciría una carrera.

### 3. Corrección alternativa: empalme de silencios

Ajustar la velocidad alarga o acorta el audio: técnicamente corrige la deriva,
pero si el tope fuera alto se oiría. Por eso hay una segunda vía: recortar o
duplicar **fragmentos de silencio** (`TRIM_MS = 10` ms,
`SILENCE_RMS = 200`, un umbral estricto que solo reconoce silencio real).

Es instantáneo y no altera la voz. Pero tiene un límite físico: solo funciona
cuando hay silencio que recortar.

> **El experimento del README lo demuestra**: con una señal de voz continua y el
> empalme desactivado, "el búfer crece hasta el tope de 1000 ms: sin silencio que
> recortar, ±0,1 % de velocidad no basta". Con la señal de silencio, funciona.

### El límite del sistema

`MAX_SPEED_PPM = 1000` es una decisión de diseño: es el máximo cambio de
velocidad que nadie oye. Pero es un tope real. Si la deriva combinada de ambos
cristales pasa de 1000 ppm, el controlador **satura** y el búfer se va igual. El
README documenta el caso: con ±1500 ppm simulados, "el tope de ±1000 ppm es
insuficiente".

---

## La trampa medir la latencia con dos relojes

La medición de latencia que usa `sent_ms` **está sesgada por la deriva**, y el
proyecto lo asume explícitamente. Por eso hay **tres** métricas distintas, no una:

| Métrica | Qué mide | ¿Fiable? |
|---|---|---|
| `latencia ms` | Emisor → receptor, con `sent_ms` | **No.** Incluye la deriva de reloj. Solo sirve como tendencia. |
| `latencia_cola_ms` | Cuánto va retrasada la reproducción respecto al audio más nuevo, **en el reloj del emisor** | Sí: al medir entero contra entero del mismo reloj, la deriva se cancela. |
| `latencia_buffer_ms` | Audio acumulado en los búferes **del PC** | Sí: no usa ningún reloj ajeno. **Es la latencia real.** |

Si `latencia_buffer_ms` está en 20 ms pero `latencia ms` dice 4000, no tenés un
problema de latencia: tenés dos relojes desalineados. Confundir esas dos señales
es el error de diagnóstico más fácil de cometer aquí.

### Un segundo reloj dentro del celular

`AudioCapturer` mezcla dos relojes a propósito (`AudioCapturer.kt:87-90`):

* `SystemClock.elapsedRealtime()` — **monotónico**, nunca salta. Se usa para la
  cadencia de captura.
* `System.currentTimeMillis()` — **el reloj de pared**, que sí salta.

El offset entre ambos se calcula **una sola vez**, al arrancar el hilo:

```kotlin
val epochOffsetMs = System.currentTimeMillis() - SystemClock.elapsedRealtime()
```

Si la sincronización NTP actúa, o el usuario cambia la hora o la zona horaria, a
media sesión, ese offset queda obsoleto y **todos los `sent_ms` posteriores salen
corridos** — para siempre, hasta reiniciar la transmisión.

El daño es acotado: como todos los paquetes posteriores se desplazan por la misma
cantidad, las comparaciones **relativas** siguen siendo válidas y el filtro de
frescura del receptor —que compara contra el paquete más nuevo, no contra la hora
absoluta— es inmune. Lo que se rompe es la métrica absoluta `latencia ms`, que
muestra un salto y no vuelve a su sitio. Es una molestia de más para diagnosticar.

---

## Cómo se diagnostica

| Métrica | Dónde | Qué ver |
|---|---|---|
| `drift ppm` | PC (`recv_ppm`) | Cuánto deriva realmente. Es el número directo. |
| `speed_ppm` | PC | La corrección aplicada. **Estable cerca de ±1000 pero no clavada en el tope** = controlador trabajando. **Pegada al tope** = saturada, falta potencia de corrección. |
| `jitter_fill` / `Colchón` | PC | Si oscila entre 3 y 5, está compensando deriva en tiempo real. |
| `latency_resets` | PC | Recortes forzosos del búfer: la deriva venció al control. |
| `latencia_buffer_ms` | PC | La real. Si es estable, no hay problema de deriva. |
| `latencia ms` | PC | Si **no** coincide con `latencia_buffer_ms`, la diferencia **es** deriva de reloj. |
| `underruns` | PC | El síntoma audible del búfer vacío. |

**Diagnóstico diferencial:**

| Síntoma | Causa probable |
|---|---|
| Underruns que aparecen a los ~10 min, sin más cambios | **Este documento.** Deriva de reloj. |
| Underruns desde el primer segundo | No es deriva. → [`throttling`](problema-throttling.md) o [`congestión`](problema-congestion-socket.md). |
| `speed_ppm` clavada en ±1000 | Deriva real > 1000 ppm. Hay que subir `MAX_SPEED_PPM` (y aceptar audible) o acortar sesiones. |
| `latencia ms` alta, `latencia_buffer_ms` baja | No hay latencia: hay dos relojes desalineados. |

**Cómo reproducirlo:** en el simulador, red *Ideal* con ±700 ppm y velocidad 8×.
El controlador debe corregir con el signo opuesto hasta saturar en ±1000 ppm, y el
búfer mantenerse estable (el panel *Deriva de reloj* lo muestra).

---

## Resumen

| | |
|---|---|
| **Qué es** | Dos cristales independientes, ±20-50 ppm, y su diferencia se acumula. |
| **Síntoma A** | El búfer se llena → crece la latencia → salto al llegar al tope de 40 ms. |
| **Síntoma B** | El búfer se vacía → underruns → cortes. |
| **Cómo se detecta** | `drift ppm` directo; `speed_ppm` estable y activo; `latencia ms` ≠ `latencia_buffer_ms`. |
| **Cómo se corrige** | Controlador PI sobre el nivel del búfer, tope de ±1000 ppm, más empalme de silencios. |
| **Su límite** | Con voz continua y deriva > 1000 ppm, saturado: el búfer se va igual. |
| **No confundir con** | Latencia real (mídela con `latencia_buffer_ms`), ni con cortes del hilo de captura. |

Continúa en: [`problema-throttling.md`](problema-throttling.md) ·
[`problema-congestion-socket.md`](problema-congestion-socket.md)