# MicStream — Micrófono del celular → PC (UDP cifrado)

Transmite el audio del micrófono de un celular **Android** a un **PC** por
UDP en la red local (LAN/WiFi), con cifrado **AES-256-GCM** por paquete y
baja latencia. El PC reproduce el audio directamente sobre **VB-Cable**
(donde OBS/Discord/Zoom pueden capturarlo como micrófono virtual).

```
   Celular (Android)                         PC (Windows / Python)
 ┌──────────────────────┐    UDP cifrado    ┌──────────────────────────────┐
 │ AudioRecord (PCM16)  │ ─────────────────> │ socket UDP -> descifrar      │
 │ AES-GCM + nonce      │  puerto 5004      │ jitter buffer -> re-muestrear │
 │ DatagramSocket       │                   │ -> VB-Cable ("CABLE In")      │
 └──────────────────────┘                   └──────────────────────────────┘
```

## Estructura

- `Android/` — app nativa en **Kotlin** (Gradle). Captura el micrófono, cifra y envía.
  Funciona con la pantalla apagada y en segundo plano mediante un **servicio en
  primer plano** con **notificación persistente** "La aplicación está transmitiendo audio".
  Captura de baja latencia (fuente `UNPROCESSED` + buffer mínimo) y preset **Opus**
  (48 kHz, ~3× menos datos) para redes con poca capacidad.
- `PC/` — receptor en **Python**. Recibe, descifra, re-muestrea y reproduce en VB-Cable.
  - Requiere `micstream_native.dll` (operaciones pesadas en C: remuestreo,
    espectro y render). Sin la DLL **no arranca** (error bloqueante); se compila
    con `PC\build_native.bat` (gcc).
  - Salida por **WASAPI** (mucho menos latencia que MME) con bloque de 5 ms.
  - `udp_mic_listener.py` — receptor por línea de comandos.
  - `udp_mic_gui.py` — receptor con interfaz gráfica: IP actual, contraseña, puerto,
    **perfiles (SQLite)**, medidor de espectro, **widget overlay para juegos**
    (click-through, no roba el foco) y **bandeja del sistema** (cerrar la ventana = seguir en segundo plano).
  - `send_tone.py` — emisor de prueba (tono sintético, PCM u Opus) para validar sin el celular.
  - `opus_codec.py` — decodificador Opus (PyAV) para el preset "opus".
  - `tests/` — 153 tests deterministas (pytest).

## Protocolo

Formato **v1** (compatibilidad) y **v2** (compacto). v2 por defecto:

| Offset | Tamaño | Campo |
|--------|--------|-------|
| 0  | 1  | Magic `0x4D` |
| 1  | 1  | Versión (2) |
| 2  | 1  | Formato: 0 = PCM16, 1 = Opus |
| 3  | 2  | Sample rate (Hz) |
| 5  | 4  | Número de secuencia |
| 9  | 4  | Session id (aleatorio por arranque) |
| 13 | 8  | `sent_ms` (epoch del emisor en milisegundos) |
| 21 | 2  | `fb_port` (puerto UDP dedicado del emisor para recibir feedback) |
| 23 | N  | Ciphertext + tag (16 B) |

- El **nonce AES-GCM (12 B) no se transmite**: se deriva como
  `session(4) || seq(4) || 0x00000000` y se reconstruye en el receptor.
  Como `(clave, session, seq)` es único, nunca se reutiliza.
- La cabecera completa se usa como *associated data*: alterar `seq`, el sample
  rate o la session invalida la autenticación.
- `sent_ms` permite **medir la latencia** (min/avg/max) en el receptor. Ojo: si
  los relojes de celular y PC no están sincronizados, la medida tiene un sesgo
  constante; la tendencia es lo que más importa.
- `fb_port` es autodescriptivo: el emisor usa un **socket dedicado** para el
  feedback y anuncia su puerto en cada paquete.
- La clave (32 B) se deriva de una contraseña compartida con
  `PBKDF2-HMAC-SHA256` (100 000 iteraciones, salt fijo) — idéntico en Kotlin y Python.
- Cifrar un paquete de ~1 KB tarda **< 0.5 ms** (aceleración por hardware).

### Presets de calidad

| Preset | Sample rate | Canales | Chunk | Tamaño paquete | Uso |
|--------|-------------|---------|-------|----------------|-----|
| Voz    | 16 kHz      | Mono    | 20 ms | ~677 B         | Mínima latencia |
| Música | 44.1 kHz    | Mono    | 5 ms  | ~477 B         | Calidad CD, baja latencia |
| Opus   | 48 kHz      | Mono    | 20 ms | ~160-570 B     | Red de poca capacidad (~3× menos datos; +~15-20 ms de códec) |

## Requisitos

- **PC**: Windows, Python 3.10+, [VB-Cable](https://vb-audio.com/Cable/) instalado.
- **Celular**: Android 8+ (API 26), mismo WiFi que el PC.

## Uso rápido

### 1. Receptor en el PC (terminal)

```powershell
cd PC
build_native.bat                 # compila micstream_native.dll (obligatoria)
python -m venv .venv
.\.venv\Scripts\python -m pip install -r requirements.txt
.\.venv\Scripts\python .\udp_mic_listener.py --port 5004 --password tu-clave
```

El receptor detecta automáticamente **VB-Cable** (`CABLE In ...`) como salida.
Para elegir otro dispositivo: `--device "Nombre"`.

Interfaz gráfica: `.\udp_mic_gui.py` (misma contraseña y puerto).

### 2. Probar sin celular (opcional)

```powershell
# en otra terminal, reproduce un tono de 440 Hz durante 10 s en VB-Cable
.\.venv\Scripts\python .\send_tone.py --ip 127.0.0.1 --port 5004 --password tu-clave --preset musica --freq 440 --duration 10
```

### 3. App en el celular

1. Instala el APK (ver `Android/README.md`).
2. Abre la app → IP del PC, puerto `5004`, la misma contraseña.
3. Presiona **Iniciar**. El audio del celular aparecerá como
   **"CABLE Output"** en la PC (puedes usarlo como micrófono en OBS/Discord/Zoom).

### 4. Probar de extremo a extremo

```powershell
cd PC
.\.venv\Scripts\python -m pytest -q        # 153 tests
```

## Rendimiento (CPU)

Las operaciones pesadas corren en **C** (`micstream_native.dll`): remuestreo
polifásico (~16× más rápido que scipy), espectro y render del espectrograma.
El overlay se dibuja con **una sola imagen por frame** (blit) en lugar de miles
de rectángulos. El receptor completo usa ~**4 % de un núcleo** (antes ~120 %).

## Widget overlay (para jugar)

- Espectrograma flotante, **siempre encima**, pero con **click-through**:
  el ratón lo atraviesa y **nunca roba el foco** del juego.
- Los picos se **normalizan en la vista** (AGC suave), así se ven aunque el
  audio sea bajo (el audio real no se toca).
- **Modo personalización** (botón en la ventana o en la bandeja): se puede
  arrastrar, y al pasar el ratón aparece un **engranaje** con ajustes
  (**opacidad mínima 20 %**, **orientación** horizontal/vertical).
- **Bandeja**: clic izquierdo abre la ventana, clic derecho ofrece
  **"Traer arriba"** (re-subir el widget por encima de todo), modo
  personalización, abrir ventana y salir.
- Nota: para verse sobre un juego, este debe estar en modo *borderless/windowed*
  (el *exclusive fullscreen* se apodera de la pantalla).

## Android: segundo plano y notificación

- La transmisión corre en un **foreground service** con `foregroundServiceType="microphone"`:
  sigue funcionando con la pantalla apagada y al cambiar de app.
- **Notificación persistente no descartable**: "La aplicación está transmitiendo audio"
  (requiere permiso `POST_NOTIFICATIONS` en Android 13+).
- Iniciar/Detener se reconcilian con una **máquina de estados en RAM** (`StreamState`),
  de modo que los toggles rápidos no dejan el estado inconsistente.
- Al primer inicio se ofrece **exención de optimización de batería** para máxima fiabilidad.
- Tests con **Robolectric** (46 unit tests en total): validan la notificación, la
  persistencia de la configuración y la detención.

## Latencia

- Salida por **WASAPI** con bloque de **5 ms** (antes MME añadía ~100-200 ms).
- Chunks de 5-20 ms + **colchón de jitter adaptativo**: empieza en 1 paquete y
  crece solo si hay underruns (hasta 6), así en una LAN estable la latencia se
  mantiene mínima.
- El **controlador de velocidad** sube/baja el re-muestreo para compensar la
  deriva de reloj; el buffer de salida está **acotado a 50 ms** (si se acumula
  más, se re-sincroniza), así la latencia no crece sin límite.
- **Anti-acumulación de latencia** (bloqueos en segundo plano): en el celular,
  `sent_ms` es el **instante real de captura** (no el de envío), de modo que si
  el hilo se atasca (throttling, pantalla apagada) el audio viejo se identifica
  como tal; el **catch-up** del capturador descarta lo ya obsoleto y reancla la
  cadencia; en el PC, un **filtro de frescura** descarta paquetes de más de
  250 ms de antigüedad (relativa al más nuevo, inmune a la deriva de reloj), el
  jitter buffer tiene **tope por tiempo** (500 ms) y el **resync está acotado
  por tiempo** (80 ms): tras un corte se reanuda con lo que haya en vez de
  esperar a rellenar el colchón (un bloqueo deja de traducirse en segundos de
  retraso). El controlador de velocidad se **resetea a 0 tras cada corte** (un
  bloqueo no es deriva de reloj).
- `latencia_cola_ms` mide cuánto va retrasada la reproducción respecto al audio
  más nuevo recibido (en el reloj del emisor, **sin deriva**); `latencia_buffer_ms`
  mide el audio acumulado en los búferes; `latencia ms` (sent_ms) incluye la
  deriva de reloj y solo sirve como tendencia. `recv_rate` (pkt/s) confirma que
  el emisor entrega a ritmo real (~50/s en "voz").
- `latencia_buffer_ms` mide la latencia REAL acumulada en los búferes del PC
  (sin depender de los relojes); `latencia ms` (sent_ms) incluye el sesgo de la
  deriva entre relojes y sirve solo como tendencia.
- VB-Cable añade ~10-20 ms propios (inherentes al cable virtual).
- Total aproximado **50-80 ms** en WiFi de una misma red (antes ~250-320 ms).
- Opus añade ~15-20 ms de códec a cambio de ~3× menos datos en la red.
- Puedes ver la **latencia medida** (min/media/máx) en el CLI y la GUI: cada
  paquete lleva el `sent_ms` del emisor.

## Fiabilidad del audio

- El búfer de jitter mantiene un colchón y, ante un corte, re-sincroniza
  (espera a rellenar el colchón, **máx. 80 ms**; pasado ese tiempo reanuda con
  lo que haya para no arrastrar retraso).
- Un controlador de velocidad (ppm) compensa la deriva de reloj entre el
  celular y la PC en sesiones largas (remuestreo adaptativo).
- Los underruns se cuentan solo mientras el stream está activo; tras la
  pausa del emisor pasan a `idle` para no engañar las estadísticas.

## Redundancia (red mala)

- El receptor estima la **pérdida** por huecos de secuencia y envía feedback
  cada segundo (datagrama `MSFB`) al **socket dedicado** del emisor (que el
  emisor anuncia con `fb_port` en cada paquete).
- Si la pérdida supera el **2 %**, el emisor **duplica** cada paquete (el
  `JitterBuffer` ya deduplica por `seq`): un paquete perdido deja de provocar
  un resync de decenas de ms. Cuando la red se estabiliza, vuelve a enviar uno.
- El feedback incluye el `seq` del último paquete recibido, para que el emisor
  mida el RTT del ciclo audio→feedback.
- Activable/desactivable con `--no-feedback` en el CLI.

## Diagnóstico en el celular

La app muestra (cada segundo, mientras transmite) las estadísticas del emisor:
- **Envío avg/max**: cuánto tarda el envío UDP de cada paquete de audio. Si
  sube a cientos de ms, hay bloqueo/congestión en el socket de envío.
- **Feedback recibidos** y **RTT avg/max**: tiempo entre enviar un paquete y
  recibir su feedback (incluye el intervalo de ~1 s del receptor). Un valor que
  crece indica acumulación en la ruta de envío o de recepción.
- **Intervalo del feedback**: debe rondar 1000 ms; si crece, el receptor o la
  red están retrasando el feedback.
- **Pérdida** y **Duplicando**: estado de la redundancia automática.

## Seguridad

- AES-256-GCM por paquete (autenticado, confidencial).
- La contraseña es el secreto compartido; úsala fuera del alcance de terceros.
- No hay handshake ni retransmisiones (por eso la latencia es mínima), pero
  cualquiera que conozca la contraseña puede descifrar.
