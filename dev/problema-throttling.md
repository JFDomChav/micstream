# Throttling — el sistema operativo le roba la CPU al hilo de captura

> El audio se corta, o llega a ráfagas, cuando la app deja de estar en primer
> plano. No es un problema de red ni de protocolo: es el sistema operativo
> decidiendo que el hilo que lee el micrófono no es prioritario.

---

## Qué es

El emisor lee el micrófono en un hilo dedicado (`AudioCapturer.kt:63`) con la
prioridad más alta posible. Ese hilo debe correr **sin interrupciones**, porque
cada microsegundo que no corre es audio que el hardware del micrófono no puede
guardar y **descarta para siempre**.

Desde Android 8 (Oreo), el sistema **no le da CPU a las apps que no están en
primer plano**. Un `Service` corriente puede pausarse, congelarse o ser matado.
Android 9 (Pie) añadió además *Doze* y *App Standby*, que son agresivos: agrupan
el acceso a red en ventanas y ralentizan los hilos de las apps inactivas.

La diferencia con MicStream es que el trabajo crítico **no puede pausarse**:

```
AudioRecord (hardware)  →  buffer del kernel  →  hilo AudioCapturer  →  cifrar  →  UDP
      ▲                                                                            
      └── si el hilo no lee a tiempo, el hardware descarta muestras. No hay rebobinado.
```

Un archivo de video pausado se reanuda donde estaba. Un micrófono, no: lo que no
se leyó, se perdió.

---

## Qué provoca que el hilo se congele

### 1. La app pasa a segundo plano

Es el caso normal: el usuario abre otra app, o bloquea la pantalla. Sin un
foreground service, el hilo de captura pasa al grupo de hilos en background y
compite por CPU con todo lo demás. En Android moderno ese grupo se agrupa en un
*cgroup* con poco presupuesto: los hilos se turnan, y entre turno y turno pasan
decenas de milisegundos.

**Mitigación ya implementada:** `MicStreamService` es un *foreground service* con
`android:foregroundServiceType="microphone"` (`AndroidManifest.xml`), respaldado
por la notificación persistente "La aplicación está transmitiendo audio". Un
servicio en primer plano **no entra en Doze** y conserva el acceso a red.

### 2. Doze (pantalla apagada, dispositivo quieto)

Doze no apaga el micrófono, pero:

* **agrupa el acceso a red** en ventanas cada pocos minutos. Un datagrama enviado
  fuera de ventana puede quedarse retenido en el kernel del sistema;
* difiere alarmas y trabajos programados;
* reduce la prioridad del grupo de hilos.

MicStream depende de **sockets UDP sin conexión**, que Doze no puede diferir de
forma fiable. Solo las transmisiones en primer plano quedan a salvo.

**Mitigación ya implementada:** `PowerManager.PARTIAL_WAKE_LOCK` y
`WifiManager.WIFI_MODE_FULL_HIGH_PERF` en `StreamingEngine.kt:104-118`, más el
diálogo de exención de optimización de batería en el primer arranque.

### 3. El planificadorCongela el hilo por prioridad

Aunque la app esté en primer plano, un hilo de prioridad normal puede no ser
programado durante decenas de ms si hay contención de CPU. Para audio eso es
inevitable: no se puede "ganarle" al planificador.

**Mitigación ya implementada:** el hilo se crea con `Thread.MAX_PRIORITY`
(`AudioCapturer.kt:64`) y se autodepura a `Process.THREAD_PRIORITY_URGENT_AUDIO`
(`AudioCapturer.kt:80`), que es la prioridad que Android reserva para audio.
Además el buffer de captura se agranda a `chunkBytes * 16` (`AudioCapturer.kt:153`)
para absorber retrasos cortos.

### 4. Un bug real: detener el motor bloquea el hilo principal

`MicStreamService.kt:28` usa un `Handler` sobre el **looper principal**, y
`doStop()` (línea 86) llama `engine.stop()` desde ahí. `AudioCapturer.stop()`
hace, en este orden:

```kotlin
running = false
thread?.interrupt()
thread?.join(500)      // ← espera hasta 500 ms en el hilo principal
thread = null
record?.stop()        // ← recién aquí se desbloquea el read() bloqueante
record?.release()
```

`AudioRecord.read()` con `READ_BLOCKING` **no responde a `Thread.interrupt()`**, y
`record.stop()` se invoca *después* del `join`. O sea: el hilo principal espera
hasta 500 ms a que el hilo de captura termine su lectura actual antes de poder
desbloquearla. Con el preset `voz` la lectura bloqueante puede tardar hasta
**320 ms** (ver la tabla de abajo), así que `join` suele agotar los 500 ms.

Consecuencia: al detener, la interfaz se congela. Con suficiente carga del
sistema, es un camino directo a un ANR.

**Arreglo:** mover `engine.stop()` fuera del hilo principal, o al menos llamar
`record?.stop()` **antes** del `join` para que el `read()` bloqueante termine de
inmediato.

---

## Cómo responde el código hoy

`AudioCapturer` tiene tres reglas que parecen contradictorias pero no lo son:

### Regla 1 — No descartar audio

El doc de `AudioCapturer.kt:17-21` es explícito: si el hilo se retrasa, **no se
tira audio**. Se lee el backlog y se manda en ráfaga:

> "así el ritmo medio real no baja y desaparece el déficit que provocaba
> underruns/cortes"

Esta es una decisión de diseño deliberada. Tirar audio baja el ritmo real de
envío, el receptor ve un hueco y lo cubre con PLC: el oyente percibe un corte.
Mandar el backlog en ráfaga mantiene el ritmo medio, aunque la emisión sea
irregular.

### Regla 2 — Reanclar la cadencia solo como último recurso

La cadencia se programa con `nextEmitMs` (`AudioCapturer.kt:87`), y el retraso se
compara contra `maxLagMs = chunkMs * 16 + 50`:

| Preset | Buffer de `AudioRecord` | `maxLagMs` |
|---|---|---|
| voz (20 ms) | 10240 B = **320 ms** | 370 ms |
| musica (5 ms) | 7040 B = **80 ms** | 130 ms |
| opus (10 ms) | 15360 B = **160 ms** | 210 ms |

Si el retraso supera `maxLagMs`, el hardware **ya perdió audio**: no tiene sentido
seguir acumulando, así que `nextEmitMs` se reancla al presente y `pendingLen` se
descarta (`AudioCapturer.kt:97-101`). Solo después de `chunkMs * 16 + 50` ms de
retraso se pierde audio, y para entonces ya es irrevocable.

### Regla 3 — `sent_ms` es el instante de captura, no el de envío

Cada chunk lleva en la cabecera el instante en que **debería** haberse capturado,
según la cadencia programada (`AudioCapturer.kt:113`), no el instante en que se
envió. Esto convierte un parón del hilo en algo **detectable**:

* el receptor compara `sent_ms` con el del paquete más nuevo y descarta lo viejo;
* lo que llega tarde se marca como viejo en vez de reproducirse con retraso.

Sin esto, un parón de 2 segundos del hilo se traduciría en **2 segundos de audio
reproducido tarde**. Con esto, se traduce en un hueco que el PLC cubre (~60 ms) y
el audio se reanuda al día. Es la diferencia entre "se corta un momento" y "se
escucha con 2 segundos de retraso".

---

## Cómo se diagnostica

**Firma en las métricas:** es la única de las tres causas que **no** se ve en
`send_avg_ms`. Si el hilo se congela 500 ms y después manda 16 paquetes de
ráfaga, `stats.recordSend` (`UdpSender.kt:86`) mide solo el coste del `send()`,
no del congelamiento. El promedio sigue pareciendo perfecto.

| Métrica | Dónde | Qué ver |
|---|---|---|
| `recv_rate` | PC (`udp_mic_gui.py`) | **Cae** a menos del ritmo nominal (50 pkt/s en `voz`). Es el indicador principal. |
| `concealed_ms` | PC | **Sube**: huecos que el PLC tuvo que rellenar. |
| `latencia ms` (sent_ms) | PC | Sube y luego se recupera de golpe — el patrón "sube y baja" es la firma del parón. |
| `loss_bp` | PC | Sube: los paquetes que salen en ráfaga se pierden con más facilidad. |

**Diagnóstico diferencial:** el throttling produce una caída de `recv_rate`
*con `send_avg_ms` normal*. Si además `send_avg_ms` sube, el problema es
congestión de socket (ver `problema-congestion-socket.md`).

**Cómo reproducirlo:** con `send_tone.py` en el PC no se puede (el problema es del
celular). Hay que arrancar la transmisión, dejar el celular en la pantalla
apagada o abrir una app pesada, y observar `recv_rate` en el receptor durante
varios minutos.

---

## Resumen

| | |
|---|---|
| **Qué es** | El sistema operativo deja de darle CPU al hilo que lee el micrófono. |
| **Cuándo pasa** | App en segundo plano, pantalla apagada, Doze, contención de CPU. |
| **Por qué es grave** | El audio no leído por el hardware se pierde de forma irrecuperable. |
| **Qué hace el código** | Foreground service + wake locks + prioridad de audio + buffer grande + cadencia programada; nunca descarta salvo que el hardware ya haya perdido el audio. |
| **Cómo se reconoce** | `recv_rate` cae mientras `send_avg_ms` sigue normal. |
| **Arreglo pendiente** | `engine.stop()` en el hilo principal con `join(500)` antes de `record.stop()`. |

Continúa en: [`problema-congestion-socket.md`](problema-congestion-socket.md) ·
[`problema-deriva-reloj.md`](problema-deriva-reloj.md)