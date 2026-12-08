# `dev/` — Simulador del flujo de datos de MicStream

Aplicación web de una sola página que **reimplementa la cadena real de comunicación**
entre el emisor Android y el receptor PC, y la hace visible: cada paquete se
construye, cifra, transmite, entrega, reordena, decodifica y reproduce con las
mismas constantes y fórmulas que el código de producción.

No es una animación hecha a mano: es el algoritmo corriendo.

---

## Cómo abrirlo

```bash
cd dev
python -m http.server 8765
# abrir http://127.0.0.1:8765/index.html
```

También funciona con `file://` (scripts clásicos, sin módulos ES). El servidor
solo evita restricciones de CORS del navegador.

**Atajos:** `Espacio` pausa/reanuda · `R` reinicia la sesión.

---

## Qué se simula, archivo por archivo

| Archivo JS | Réplica de | Qué hace aquí |
|---|---|---|
| `core/crypto.js` | `Crypto.kt`, `PacketBuilder.kt`, `mp_protocol.py` | PBKDF2-HMAC-SHA256, AES-256-GCM, GHASH, CRC-free nonce derivado. **Síncrono a propósito.** |
| `core/protocol.js` | `Protocol.kt`, `PacketBuilder.kt`, `mp_protocol.py` | Cabecera v2 de 23 B, datagrama `23 + payload + 16`, presets, feedback de 12 B. |
| `core/dsp.js` | `native/micstream_native.c`, `plc.py` | Remuestreador polyfase de 48 taps con velocidad en ppm, PLC por forma de onda, empalme de silencios, FFT. |
| `core/receiver.js` | `jitter_buffer.py`, `pipeline.py` | Jitter buffer, ocultación de huecos, controlador de deriva, topes de latencia, concatenación de los paquetes en el flujo de salida. |
| `core/sender.js` | `AudioCapturer.kt`, `OpusEncoder.kt`, `UdpSender.kt`, `SenderStats.kt` | Búfer triple de tres ranuras en ciclo, cadencia programada, acumulación sin descartes, dos sockets, redundancia entre frames, RTT. |
| `core/network.js` | — | Latencia de un sentido, jitter gaussiano, pérdida en ráfagas, reordenación. |
| `core/sim.js` | — | Los dos relojes (móvil y PC), los tres hilos de cada lado y el bucle de audio. |

### Fidelidad verificable

El botón **«Ejecutar autoverificación criptográfica»** de la barra lateral
comprueba, contra vectores externos al navegador:

* **FIPS-197** — S-box y cifrado de bloque AES-128 / 192 / 256.
* **NIST SP 800-38D** — AES-GCM, casos 1 a 4.
* **El vector cross-language del propio repositorio** (`PacketBuilderTest.kt:94`)
  — el paquete v2 completo de 679 bytes, byte a byte, incluyendo cabecera,
  texto cifrado y tag.
* Que alterar el `seq` de la cabecera invalida el tag (la cabecera es el
  *associated data*).

El remuestreador se validó aparte contra el C: identidad exacta a la misma tasa,
`up/down` correcto en 44100→48000 y `±ppm` exactos (48048 muestras en 1 s con
+1000 ppm).

---

## Números que produce

Valores exactos del código, comprobados contra el repositorio:

| Preset | Frecuencia | Chunk | Frame | Payload | Datagrama | Ritmo | Coste |
|---|---|---|---|---|---|---|---|
| `voz` | 16 000 Hz | 20 ms | — | 640 B | **679 B** | 50 paq/s | 271,6 kbit/s |
| `musica` | 44 100 Hz | 5 ms | — | 440 B | **479 B** | 200 paq/s | 766,4 kbit/s |
| `opus` | 48 000 Hz | 10 ms | 20 ms (1920 B) | ~180–350 B | 39 + payload | 50 paq/s | ~90–190 kbit/s |

Clave: PBKDF2-HMAC-SHA256, 100 000 iteraciones, sal `mic-stream-v1`, AES-256.
Nonce de 12 B **derivado** de `session(4) ‖ seq(4) ‖ 0³²`, no transmitido.
Tag GCM de 128 bits al final. Todo big-endian.

Presupuesto de latencia del receptor: colchón inicial 3 paquetes → 5 máximo,
zona muerta ±1 paquete, tope de velocidad ±1000 ppm (0,1 %), tope del jitter
buffer 1000 ms, tope del buffer de salida 40 ms, PLC máximo 60 ms por hueco.

---

## Los siete paneles

**Búferes.** El emisor acumula la captura en un **búfer triple**: tres ranuras
idénticas en las que se escribe en ciclo — la 1, luego la 2, luego la 3 y
después se vuelve a la 1. Cada ranura guarda lo justo para un paquete (960
muestras = un frame de Opus de 20 ms, o un chunk PCM): cuando se llena, se
sella y ese bloque se convierte en el datagrama que sale por el socket, que la
ranura queda vacía para el siguiente ciclo. En el panel se ven las tres
ranuras llenándose, el puntero de escritura saltando de una a otra y el
destello verde de la que acaba de convertirse en paquete. A la derecha, la
cinta del receptor: cada paquete que llega se decodifica y **se concatena** al
final del flujo (`outBuf`), del que el callback de audio arranca bloques de
5 ms; los huecos que quedan entre paquetes los rellena el PLC y salen
marcados en magenta.

**Topología (centro).** La cadena completa con los paquetes viajando por el cable
en tiempo real: cian = audio, violeta con halo = redundancia entre frames, ✕ rojo
= perdido, puntos verdes = datagramas `MSFB` de feedback volviendo al `fbSocket`.
Los nodos con actividad anómala se encienden en ámbar (el socket del emisor cuando
la redundancia está activa, el PLC cuando hay ocultaciones, la concatenación
cuando el flujo de salida se acerca al tope de 40 ms).

**Paquete.** Volcado hexadecimal del datagrama en vuelo con una bracket por campo
de la cabecera, marcas de zona AAD / texto cifrado / tag, el nonce derivado
campo a campo y el desglose del tamaño en bytes.

**Jitter buffer.** Una casilla por `seq`: pendiente, servido, perdido, con marca
de copia redundante. Debajo, las muestras que el PLC ocultó en ese hueco y la
línea de relleno objetivo adaptativo.

**Deriva de reloj.** Los ppm aplicados frente a la estimación por tasa de
llegada (que el código real calcula pero *excluye del control* por su ruido), y
debajo el nivel del búfer, el objetivo y la media móvil — es decir, la entrada
real del controlador.

> Para verla actuar: red *Ideal*, ±700 ppm y velocidad 8×. El controlador satura
> en −1000 ppm y el buffer se mantiene estable.

**Latencia.** Cascada de presupuesto (captura+Opus, red, jitter, buffer de
salida, COLA) y evolución temporal. Distingue las dos medidas que da el código:
`latency_buffer_ms` (independiente de los relojes) y `latency_cola_ms` (medida en
el reloj del emisor).

**Audio y espectro.** Los bloques de 5 ms que reproduce `sounddevice`, con las
franjas que el PLC rellenó, y el espectrograma en escala logarítmica.

---

## Experimentos que Merecen la pena

| Experimento | Qué observar |
|---|---|
| Red *Ideal* + ±700 ppm, 8× | El controlador corrige la deriva con el signo opuesto hasta saturar en ±1000 ppm. |
| Preset *Música* | 200 paquetes de 479 B por segundo: 766 kbit/s, cinco veces más que voz. |
| Red *4G* | `loss_bp` supera 200 → el emisor activa la redundancia y duplica casi todo. |
| Desactivar *Ocultación PLC* | Los huecos se convierten en cortes secos y el número de underruns deja de crecer: el PLC no *evita* el underrun, amortigua su efecto. |
| Desactivar *Empalme de silencios* y usar una señal con voz continua | El búfer crece hasta el tope de 1000 ms: sin silencio que recortar, ±0,1 % de velocidad no basta. Con la señal *Silencio* el recorte funciona. |
| *Parones del hilo de captura* | El audio se acumula y sale en ráfaga; el ritmo medio no baja y no se descarta nada. Solo hay reanclaje si el retraso supera `chunkMs·16 + 50` ms. |
| Deriva ±1500 ppm | El tope de ±1000 ppm es insuficiente: el búfer deriva y acaba descartando por el tope de tiempo. |
| Panel *Búferes* con red *4G* | La cinta del receptor se rompe: los paquetes que faltan no se concatenan y el hueco aparece relleno por el PLC. |
| Preset *Voz* en *Búferes* | Cada chunk de 20 ms llena una ranura exacta: no hay acumulación intermedia, el ciclo 1→2→3 es de 60 ms. Con *Opus* cada ranura tarda dos chunks de 10 ms en llenarse. |

---

## Los tres enemigos de la calidad

Tres fallos distintos producen síntomas parecidos ("se corta el audio") y tienen
**firmas distintas en las métricas**. Antes de tocar código, hay que saber cuál
de los tres es:

| Documento | Qué es | Firma en las métricas |
|---|---|---|
| [`problema-throttling.md`](problema-throttling.md) | El sistema operativo congela el hilo de captura. El audio no leído por el hardware se pierde. | `recv_rate` **cae** mientras `send_avg_ms` sigue normal. |
| [`problema-congestion-socket.md`](problema-congestion-socket.md) | El socket de envío se atasca (buffer del kernel, red, WiFi en ahorro, coste por paquete). Se propaga al hilo de captura. | `send_avg_ms` y `send_max_ms` **altos**, con `loss_bp` alto. |
| [`problema-deriva-reloj.md`](problema-deriva-reloj.md) | Los dos cristales (celular y PC) no coinciden ±50 ppm y la diferencia se acumula. Inevitable en sesiones largas. | Underruns que aparecen a los ~10 min; `speed_ppm` estable; `latencia ms` ≠ `latencia_buffer_ms`. |

Los tres tienen una **tabla de diagnóstico diferencial** que permite separarlos
mirando solo las métricas, sin reproducir el fallo.

---

## Alcance y honestidad

* **Opus está modelado, no codificado.** El codificador real es `MediaCodec`
  (`audio/opus`, 128 kbit/s, frames de 20 ms). Aquí el tamaño del frame se
  calcula con ese mismo presupuesto de bits, modulado por el contenido real de la
  señal (silencio, voz, música), y la salida del decodificador es el PCM del
  frame pasado por un limitador de banda de 15 kHz. Los bytes del payload son
  sintéticos; su longitud —que es lo que viaja— es fiel.
* **La red es un modelo**, no un trace real: latencia base + jitter gaussiano,
  pérdida en desvanecimientos y reordenación.
* **El búfer triple no está en el código de producción**: es la etapa que se ha
  añadido para que se vea el agrupamiento del audio en el emisor. Su ciclo de
  tres ranuras y la regla «ranura llena ⇒ paquete» son lo que se simula; el
  volumen de cada ranura es el tamaño real de un paquete del preset.
* El resto —cifrado, protocolo, jitter buffer, PLC, remuestreador, controlador de
  deriva, contadores, bucle de audio— es puerto directo, con las constantes y las
  fórmulas copiadas de las fuentes y el número de línea anotado en cada bloque.