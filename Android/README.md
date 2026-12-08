# App Android (Kotlin)

Captura el micrófono (PCM16), cifra con AES-256-GCM y envía por UDP al PC.

## Compilar

Con Android Studio: abre la carpeta `Android/` y ejecuta **Run** sobre el
dispositivo, o desde terminal:

```powershell
$env:JAVA_HOME = "C:\Program Files\Java\jdk-22"   # o el JDK de Android Studio
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
.\gradlew.bat assembleDebug
```

El APK queda en `app/build/outputs/apk/debug/app-debug.apk`.

Instalar en el celular (USB debugging):

```powershell
& "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe" install -r app\build\outputs\apk\debug\app-debug.apk
```

## Uso

1. Abre **MicStream**.
2. **IP del PC** (averígualo con `ipconfig` en el PC — mismo WiFi).
3. **Puerto** (5004 por defecto; debe coincidir con el receptor).
4. **Contraseña** (debe ser idéntica en PC y celular).
5. Preset: **Voz** (16 kHz), **Música** (44.1 kHz) u **Opus** (48 kHz, ~3×
   menos datos; ideal para redes con poca capacidad).
6. **Iniciar**. El audio aparece como "CABLE Output" en el PC.

> La interfaz no dibuja espectrograma ni gráficas: mientras transmites solo se
> muestran las estadísticas de texto (envíos, RTT, pérdida). Se quitó el
> espectrograma porque su FFT + dibujo por frame consumía CPU y batería sin
> aportar nada a la transmisión.

### Reproducir música desde Drive (MVP)

Sirve para probar la transmisión con audio conocido, sin micrófono:

1. Pulsa **Reproducir música desde Drive**.
2. **client_secret**: elige el mismo `client_secret_*.json` que usa SimplePlayer
   (cliente OAuth de escritorio). Se abre el selector de archivos del teléfono.
3. **Conectar** → se abre el navegador, inicias sesión con tu cuenta y vuelves
   solo a la app (redirect de loopback en `127.0.0.1`, PKCE).
4. Navega hasta tu carpeta de música y toca una canción: se **descarga entera**
   a la caché y empieza a transmitirse.
5. **Pausar/Reanudar** aparece en la pantalla principal mientras suena.

Detalles:

- Alcance `drive.readonly` (solo lectura). El token queda en las preferencias de
  la app (texto plano; es un MVP local).
- No hace falta crear un cliente Android ni compilar el Client ID dentro: se
  reutiliza el JSON. El token de acceso caduca en ~1 h y se refresca solo.
- La canción se transmite con el preset **Música** a la **tasa del propio
  archivo** (sin remuestrear), así el PC recibe exactamente lo que decodificó el
  códec. Solo se baja a 48 kHz si el archivo es de tasa superior.
- Se decodifica con `MediaExtractor` + `MediaCodec` a PCM16 mono y se entrega en
  chunks de 5 ms con la misma cadencia que el micrófono.
- Al terminar la canción, la transmisión se detiene sola.

> Nota (Opus): el preset Opus usa el codificador de MediaCodec del dispositivo.
> Si no está disponible, la app cae automáticamente a PCM. Añade ~15-20 ms de
> latencia de códec a cambio de muchos menos bytes en la red.

## Perfiles

- Guarda la IP, el puerto, la contraseña y el preset en SQLite (`profiles.db`).
- Fila **Perfil** en la app: selecciona un perfil para autocompletar los campos,
  **Guardar** lo guarda (pide nombre) y **Eliminar** lo borra. (Contraseña en
  texto plano en la base de la app.)

## Segundo plano y pantalla apagada

- La transmisión corre en un **servicio en primer plano**
  (`MicStreamService`) con `foregroundServiceType="microphone"`: sigue
  funcionando al cambiar de app y con la pantalla apagada.
- Se muestra una **notificación persistente** "La aplicación está transmitiendo
  audio" que no se puede quitar mientras se transmite.
- Iniciar/Detener se serializan y se reconcilian con la **máquina de estados
  `StreamState`** (persistida en RAM del proceso): los toggles rápidos no dejan
  el sistema "transmitiendo" o "detenido" de forma incorrecta.
- Al primer inicio se ofrece **exención de optimización de batería** (recomendado
  para que el sistema no suspenda la app).
- Permisos: `RECORD_AUDIO` y `POST_NOTIFICATIONS` (Android 13+) se piden al pulsar
  Iniciar.

## Baja latencia y robustez

- Captura con fuente **`UNPROCESSED`** (evita el DSP del sistema: AEC/NS/AGC) y
  **buffer de captura de 8 chunks** (tolerancia al jitter del hilo sin perder
  audio). Si un dispositivo no soporta `UNPROCESSED`, cae a `MIC`.
- El hilo de captura corre con **prioridad de audio urgente**, acumula las
  **lecturas parciales** de `AudioRecord` (no las descarta) y, si el sistema lo
  retrasa en segundo plano, lee el backlog y lo envía en ráfaga: **no tira
  audio** salvo que el propio buffer del hardware ya lo haya perdido.
- El `sent_ms` del paquete es el **instante real de captura** (cadencia del
  chunk, anclada al reloj de pared): si el audio quedó atascado por un bloqueo,
  el receptor lo ve como viejo y lo descarta en vez de reproducirlo tarde.
- Protocolo **v2**: cabecera compacta (23 B) y nonce derivado de `session+seq`
  (no se transmite el nonce de 12 B), lo que reduce el peso por paquete.
- **Dos sockets independientes** (diseño sólido, sin fugas): uno envía el audio
  y otro recibe el feedback en un puerto dedicado que se anuncia en cada
  cabecera (`fb_port`). Al no compartir socket, el envío nunca se bloquea por el
  hilo de feedback (antes compartían `DatagramSocket`, cuyos `send`/`receive`
  se excluyen mutuamente y retrasaban la captura).
- **Redundancia automática**: si la pérdida supera el 2 %, cada paquete se envía
  dos veces (el receptor ya deduplica por seq).
- **Estadísticas de diagnóstico** (se muestran en la pantalla mientras
  transmites): tiempo de envío avg/max, RTT del ciclo audio→feedback, intervalo
  del feedback, pérdida y estado de duplicación.

## Tests unitarios (JVM + Robolectric)

```powershell
.\gradlew.bat testDebugUnitTest
```

- `CryptoTest` / `PacketBuilderTest`: vector cross-language byte a byte (v1 y v2).
- `StreamConfigTest`: validación de IP/puerto/contraseña/preset y tamaños de chunk.
- `ProfileStoreTest` (Robolectric): CRUD de perfiles en SQLite (guardar/listar,
  upsert por nombre, eliminar, persistencia entre instancias).
- `MicStreamServiceTest` (Robolectric, `@Config(sdk=[33])`): la notificación
  persistente con el texto correcto y ongoing, la persistencia/restauración de
  la configuración y la detención del motor.
- `UdpSenderTest`: parseo del feedback (pérdida + echo_seq) y umbral de duplicación.
- `SenderStatsTest`: acumulación de envios/RTT/intervalo (pura, en JVM).
- `OpusEncoderTest`: lógica de acumulación de frames (pura, en JVM).
- `AudioCapturerTest` (Robolectric): fuente `UNPROCESSED` y selección de buffer.
- `DriveClientTest`: parseo del `client_secret` (installed/web), remuestreador
  lineal (tasa media y upsample), PCM16 little-endian y `StreamConfig` con
  archivo.

## Clases

| Archivo | Responsabilidad |
|---------|-----------------|
| `Protocol.kt` | Constantes del protocolo v1/v2 y presets (espejo de `mp_protocol.py`) |
| `Crypto.kt` | PBKDF2-HMAC-SHA256, nonces y session id |
| `PacketBuilder.kt` | Cabecera v1/v2 + AES-GCM (nonce derivado en v2) |
| `StreamConfig.kt` | Configuración de transmisión (validación, archivo opcional) |
| `ProfileStore.kt` | Perfiles en SQLite (CRUD) |
| `AudioCapturer.kt` | `AudioRecord` PCM16 de baja latencia (UNPROCESSED + buffer 4×) |
| `PcmFileSource.kt` | Decodifica una canción a PCM16 mono y la emite con la cadencia del micrófono |
| `UdpSender.kt` | Dos sockets UDP dedicados (audio + feedback), duplicación automática |
| `SenderStats.kt` | Estadísticas de diagnóstico del emisor (envío, RTT, pérdida) |
| `OpusEncoder.kt` | Codificador Opus (MediaCodec) con fallback a PCM |
| `StreamingEngine.kt` | Fuente (micrófono o archivo) → cifra → envía (PCM/Opus) |
| `MicStreamService.kt` | Foreground service + notificación persistente; pausa/reanuda |
| `MainActivity.kt` | UI, permisos, control del servicio, exención de batería |
| `DriveClient.kt` | OAuth (loopback + PKCE) con el `client_secret`, listado y descarga de Drive |
| `DriveActivity.kt` | Selector de `client_secret`, navegador de carpetas y reproducción |
