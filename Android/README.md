# App Android (Kotlin)

Captura el micrófono (PCM16), cifra con AES-256-GCM y envía por UDP al PC.

## Compilar

Con Android Studio: abre la carpeta `Android/` y ejecuta **Run** sobre el
dispositivo, o desde terminal:

```powershell
$env:JAVA_HOME = "C:\Program Files\Java\jdk-22"   # Java 25 no es compatible con Gradle 8.14/AGP 8.13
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
2. **Perfil** (arriba): elige un perfil guardado o crea uno con los datos de
   conexión. El último perfil se carga al abrir la app.
3. **IP del PC** (averígualo con `ipconfig` en el PC — mismo WiFi).
4. **Puerto** (5004 por defecto; debe coincidir con el receptor).
5. **Contraseña** (debe ser idéntica en PC y celular).
6. **Calidad**:
   - **Económico**: Opus 64 kbps · 8 kB/s.
   - **Equilibrado**: Opus 128 kbps · 16 kB/s.
   - **Máxima**: PCM 48 kHz · 768 kbps · 96 kB/s (red local).
7. **Transmitir** (abajo, centrado). El audio aparece como "CABLE Output" en el PC.

Mientras transmite, la conexión, el perfil y la calidad se bloquean; el botón
pasa a **Detener** y se muestran los contadores (envíos, RTT y pérdida) una vez
por segundo. No hay barras ni animaciones en bucle.

## Perfiles

- Guarda la IP, el puerto, la contraseña y la calidad en SQLite (`profiles.db`).
- **Guardar perfil** pide un nombre y **Eliminar perfil** borra el seleccionado.
- El nombre del último perfil se guarda en `SharedPreferences` (`micstream`,
  clave `last_profile`) y se recarga al abrir la app.
- Los perfiles antiguos con presets `voz`, `musica` u `opus` se mapean
  automáticamente a Económico, Máxima y Equilibrado.

## Segundo plano y pantalla apagada

- La transmisión corre en un **servicio en primer plano**
  (`MicStreamService`) con `foregroundServiceType="microphone"`: sigue
  funcionando al cambiar de app y con la pantalla apagada.
- Se muestra una **notificación persistente** "La aplicación está transmitiendo
  audio" que no se puede quitar mientras se transmite.
- Iniciar/Detener se serializan y se reconcilian con la **máquina de estados
  `StreamState`** (persistida en RAM del proceso): los toggles rápidos no dejan
  el sistema "transmitiendo" o "detenido" de forma incorrecta.
- En reposo se muestra una tarjeta **Segundo plano** para pedir la exención de
  optimización de batería (recomendado para que el sistema no suspenda la app).
- Permisos: `RECORD_AUDIO` y `POST_NOTIFICATIONS` (Android 13+) se piden al
  pulsar Transmitir.

## Baja latencia y robustez

- Captura con fuente **`UNPROCESSED`** (evita el DSP del sistema: AEC/NS/AGC) y
  **buffer de captura de 16 chunks** (tolerancia al jitter del hilo sin perder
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
  hilo de feedback.
- **Redundancia automática**: si la pérdida supera el 2 %, cada paquete se envía
  dos veces (el receptor ya deduplica por seq).
- **Estadísticas de diagnóstico** (se muestran en la pantalla mientras
  transmites): envíos, RTT del ciclo audio→feedback y pérdida.

## Tests unitarios (JVM + Robolectric)

```powershell
.\gradlew.bat testDebugUnitTest
```

- `CryptoTest` / `PacketBuilderTest`: vector cross-language byte a byte (v1 y v2).
- `StreamConfigTest`: validación de IP/puerto/contraseña y mapeo de presets.
- `ProfileStoreTest` (Robolectric): CRUD de perfiles en SQLite (guardar/listar,
  upsert por nombre, eliminar, persistencia entre instancias).
- `MicStreamServiceTest` (Robolectric, `@Config(sdk=[33])`): la notificación
  persistente con el texto correcto y ongoing, la persistencia/restauración de
  la configuración y la detención del motor.
- `MainActivityTest` (Robolectric): el botón inferior refleja el estado real del
  servicio ("Transmitir"/"Detener").
- `UdpSenderTest`: parseo del feedback (pérdida + echo_seq) y umbral de duplicación.
- `SenderStatsTest`: acumulación de envíos/RTT/intervalo (pura, en JVM).
- `OpusEncoderTest`: lógica de acumulación de frames (pura, en JVM).
- `AudioCapturerTest` (Robolectric): fuente `UNPROCESSED` y selección de buffer.

## Clases

| Archivo | Responsabilidad |
|---------|-----------------|
| `Protocol.kt` | Constantes del protocolo v1/v2, presets y calidades |
| `Crypto.kt` | PBKDF2-HMAC-SHA256, nonces y session id |
| `PacketBuilder.kt` | Cabecera v1/v2 + AES-GCM (nonce derivado en v2) |
| `StreamConfig.kt` | Configuración de transmisión (validación) |
| `ProfileStore.kt` | Perfiles en SQLite (CRUD) |
| `AudioCapturer.kt` | `AudioRecord` PCM16 de baja latencia (UNPROCESSED + buffer 16×) |
| `UdpSender.kt` | Dos sockets UDP dedicados (audio + feedback), duplicación automática |
| `SenderStats.kt` | Estadísticas de diagnóstico del emisor (envío, RTT, pérdida) |
| `OpusEncoder.kt` | Codificador Opus (MediaCodec) con fallback a PCM |
| `StreamingEngine.kt` | Micrófono → cifra → envía (PCM/Opus) |
| `MicStreamService.kt` | Foreground service + notificación persistente |
| `MainActivity.kt` | UI, perfiles, permisos, control del servicio y batería |
