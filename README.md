<p align="center">
  <img src="logo/logo_sin_fondo.png" alt="MicStream" width="140">
</p>

<h1 align="center">MicStream</h1>

<p align="center">
  Micrófono inalámbrico de Android a PC por UDP cifrado, con baja latencia.
</p>

**MicStream** convierte un teléfono Android en un micrófono para el PC a través
de la red local. El audio se captura en el móvil, se cifra con AES-256-GCM y se
envía por UDP al receptor de escritorio, que lo reproduce en una entrada de
audio virtual (VB-Cable). Desde ahí lo pueden usar OBS, Discord, Zoom, Teams o
cualquier aplicación que acepte un micrófono del sistema.

El receptor actual es **100 % Rust** (GUI Slint + CLI) y todo el camino de
recepción vive en `PC-Rust/`.

Hecho con **Rust** y **Slint**:

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

Descarga la última versión desde
[Releases](https://github.com/JFDomChav/micstream/releases).

> **Estado:** proyecto personal, probado en LAN con **VB-Cable**. Otras entradas
> virtuales (VoiceMeeter, virtual audio cables de terceros, etc.) no se han
> probado; pueden funcionar, pero no están validadas.

---

## Contenido

- [Qué hace](#qué-hace)
- [Arquitectura](#arquitectura)
- [Requisitos](#requisitos)
- [Puesta en marcha](#puesta-en-marcha)
- [Receptor de PC (GUI)](#receptor-de-pc-gui)
- [CLI](#cli)
- [Android](#android)
- [Estructura del repositorio](#estructura-del-repositorio)
- [Solución de problemas](#solución-de-problemas)
- [Seguridad y privacidad](#seguridad-y-privacidad)
- [Limitaciones conocidas](#limitaciones-conocidas)
- [Licencia](#licencia)

---

## Qué hace

- **Audio del micrófono del móvil en el PC** por Wi-Fi/LAN, sin cables y sin
  pasar por la nube.
- **Cifrado por paquete** con AES-256-GCM y clave derivada de una contraseña
  compartida con PBKDF2-HMAC-SHA256 (100 000 iteraciones).
- **Baja latencia**: captura en bloques de 5–20 ms, buffer de jitter corto,
  PLC para pérdidas puntuales y corrección de deriva de reloj.
- **Opus o PCM**: el emisor Android ofrece Económico (Opus 64 kbps),
  Equilibrado (Opus 128 kbps) y Máxima (PCM 48 kHz, 768 kbps). El receptor
  acepta ambos formatos.
- **Receptor de escritorio nativo**: GUI Slint, bandeja del sistema, overlay
  para juegos y CLI.
- **Ecualizador gráfico de 10 bandas** en el receptor, con presets, preamp y
  cambios en vivo.
- **Overlay configurable**: tamaño, orientación, opacidad, posición y modo de
  edición para arrastrarlo.
- **Perfiles**: IP, puerto, contraseña y calidad guardados en SQLite; el último
  perfil se recuerda.
- **Sin instalador**: el `.exe` es portable.

---

## Arquitectura

```text
┌──────────────────────────── Android (Kotlin) ────────────────────────────┐
│  AudioRecord (PCM16)                                                     │
│        │                                                                 │
│        ├─► OpusEncoder (MediaCodec) ──┐                                  │
│        └─► PCM16 directo ─────────────┤                                  │
│                                       ▼                                  │
│                        PacketBuilder v2 + AES-256-GCM                    │
│                                       │                                  │
│                              UdpSender (audio + feedback)                │
└───────────────────────────────────────┼──────────────────────────────────┘
                                        │ UDP :5004 (LAN)
┌───────────────────────────────────────▼──────────────────────────────────┐
│                         PC · MicStream Rust                              │
│  NetListener ─► PacketRing SPSC ─► Worker (descifra) ─► Jitter/dedup     │
│                                                       │                  │
│                                                       ▼                  │
│  Pipeline (Opus decode · resample · PLC · deriva · EQ · declick)         │
│                                                       │                  │
│                                                       ▼                  │
│  cpal / WASAPI ─► CABLE Input (VB-Cable) ─► OBS / Discord / Zoom         │
│                                                       │                  │
│  GUI Slint · Overlay Win32 layered · Bandeja · CLI                       │
└──────────────────────────────────────────────────────────────────────────┘
```

### Emisor Android

| Módulo | Responsabilidad |
|---|---|
| `AudioCapturer.kt` | `AudioRecord` PCM16 mono, fuente `UNPROCESSED` cuando está disponible, prioridad de audio y lectura del backlog. |
| `OpusEncoder.kt` | Codificación Opus por `MediaCodec`; si el dispositivo no tiene encoder, cae a PCM. |
| `Crypto.kt` / `PacketBuilder.kt` | PBKDF2, AES-256-GCM, nonce derivado, cabecera v2 y feedback. |
| `UdpSender.kt` | Sockets UDP dedicados para audio y feedback; redundancia automática con pérdida. |
| `MicStreamService.kt` | Servicio en primer plano con notificación persistente; sigue con la pantalla apagada. |
| `ProfileStore.kt` | Perfiles en SQLite. |
| `MainActivity.kt` | UI: perfiles, conexión, calidad, estado y transmisión. |

### Receptor Rust (`PC-Rust/`)

| Crate | Responsabilidad |
|---|---|
| `micstream-core` | Protocolo/cifrado, anillo SPSC, jitter, worker, pipeline DSP, EQ, audio cpal, sesión y estadísticas. |
| `micstream-app` | GUI Slint, perfiles, ajustes, overlay nativo Win32, bandeja y ecualizador. |
| `micstream-cli` | Receptor sin interfaz para scripts y diagnóstico. |

El camino caliente está diseñado para no asignar memoria, no tomar locks y no
hacer I/O en el callback de audio. El anillo de paquetes es SPSC; el jitter se
ordena sobre una ventana fija; el ecualizador usa coeficientes precalculados y
se actualiza una vez por bloque.

### Protocolo

Formato **v2** (por defecto), cabecera de 23 bytes:

| Campo | Bytes | Notas |
|---|---:|---|
| Magic | 1 | `0x4D` |
| Versión | 1 | `2` |
| Formato | 1 | PCM16 = 0, Opus = 1 |
| Sample rate | 2 | Hz |
| Secuencia | 4 | `seq` |
| Sesión | 4 | Aleatoria por arranque |
| `sent_ms` | 8 | Epoch del emisor |
| `fb_port` | 2 | Puerto de feedback del emisor |
| Cifrado + tag | N + 16 | AES-256-GCM |

- El **nonce no se transmite**: se deriva de `session || seq || 0`.
- La cabecera completa es *associated data*: alterar `seq`, la tasa o la sesión
  invalida la autenticación.
- El receptor también acepta paquetes **v1** por compatibilidad.
- `sent_ms` permite medir latencia; con relojes desincronizados hay un sesgo
  constante, pero la tendencia es útil.

### Calidades del emisor

| Nivel | Códec | Frecuencia | Ancho de banda | Datos |
|---|---|---|---:|---:|
| Económico | Opus | 48 kHz | 64 kbps | 8 kB/s |
| Equilibrado | Opus | 48 kHz | 128 kbps | 16 kB/s |
| Máxima | PCM16 | 48 kHz | 768 kbps | 96 kB/s |

Opus añade ~15–20 ms de códec; PCM no comprime y necesita una LAN estable.

---

## Requisitos

### Para usar el receptor

- **Windows 10/11 de 64 bits**.
- **VB-Cable** instalado (o una entrada virtual equivalente; solo VB-Cable está
  probado). Es donationware y **no se incluye** en los binarios de MicStream:
  descárgalo de <https://vb-audio.com/Cable/>. Para uso profesional o
  empresarial revisa la licencia de VB-Audio.
- El PC y el móvil en la **misma red local** (misma Wi-Fi/LAN).
- Puerto **UDP 5004** permitido en el Firewall de Windows (la app puede pedirlo
  la primera vez).
- En el móvil: **Android 8.0 o superior** (API 26), micrófono y el APK de
  MicStream.

### VB-Cable en dos frases

VB-Cable crea dos extremos: **`CABLE Input` (reproducción)** y **`CABLE Output`
(grabación)**. MicStream reproduce en `CABLE Input`; en OBS/Discord/Zoom eliges
`CABLE Output` como micrófono.

---

## Puesta en marcha

1. Instala **VB-Cable** y reinicia si el instalador lo pide.
2. Descomprime el ZIP de [Releases](https://github.com/JFDomChav/micstream/releases)
   y abre `MicStream.exe` en el PC.
3. Comprueba que la **Salida** sea `CABLE Input` (o el dispositivo virtual que
   uses). Anota la **IP local** que muestra la app.
4. Instala el APK Android, crea un perfil con esa IP, el puerto `5004` y la
   misma contraseña.
5. Pulsa **Transmitir** en el móvil y **Encender** en el PC si aún no está
   recibiendo.
6. En OBS/Discord selecciona **`CABLE Output`** como micrófono.
7. Ajusta el **Ecualizador** y el **Overlay** desde la app del PC.

La contraseña debe ser idéntica en ambos lados. Si no coincide, el receptor
cuenta los paquetes como `auth_errors` y no reproduce nada.

---

## Receptor de PC (GUI)

`MicStream.exe` abre una ventana sin bordes con cinco pestañas:

- **Panel** — estado, medidor de entrada, conexión (IP/puerto/contraseña),
  perfiles y salida de audio.
- **Ecualizador** — 10 bandas ISO (31 Hz–16 kHz), presets (`flat`, `voz`,
  `podcast`, `musica`, `graves`, `agudos`), preamp y curva en vivo.
- **Overlay** — switch para mostrarlo, **Editar posición** para arrastrarlo,
  opacidad, ancho y alto, y orientación horizontal/vertical. Los límites de
  tamaño se ajustan a la resolución de la pantalla.
- **Ajustes** — siempre arriba, iniciar minimizado, cerrar a la bandeja y
  opciones avanzadas.
- **Rendimiento** — contadores de red, jitter, underruns, latencia y deriva.

Detalles:

- Cerrar la ventana la oculta en la bandeja (si está activado); el menú de la
  bandeja permite abrirla, traer el overlay al frente o salir.
- El overlay es *click-through* salvo en **Editar posición**, donde se puede
  arrastrar. Las barras tienen una transición suave para no saltar de golpe.
- Los perfiles guardan IP, puerto, contraseña y dispositivo de salida en
  `profiles.db`.
- Los cambios de EQ se aplican sin reiniciar la sesión.

### Autodiagnóstico

```powershell
.\MicStream.exe --selfcheck
.\MicStream.exe --selfcheck-quiet   # solo escribe el informe
```

Genera `micstream_selfcheck.txt` y `micstream.log` junto al `.exe` (o en
`%APPDATA%\MicStream` si la carpeta no es escribible).

---

## CLI

`micstream-cli.exe` es el receptor sin interfaz. Escucha en todas las interfaces
locales y no necesita IP:

```powershell
.\micstream-cli.exe --password "tu-clave"
```

### Opciones

| Opción | Por defecto | Descripción |
|---|---|---|
| `--port <u16>` | `5004` | Puerto UDP de escucha. |
| `--password <texto>` | — | Contraseña compartida (obligatoria). |
| `--device <nombre\|índice>` | VB-Cable si existe; si no, salida por defecto | Dispositivo de salida. Acepta nombre, fragmento o índice. |
| `--output-rate <Hz>` | La del dispositivo | Fuerza la tasa de salida. |
| `--blocksize-ms <ms>` | `5` | Bloque solicitado a WASAPI/cpal. |
| `--buffer-packets <n>` | `3` | Paquetes de arranque (colchón inicial). |
| `--max-buffer-packets <n>` | `5` | Colchón máximo antes de recortar. |
| `--no-feedback` | desactivado | No pide feedback al emisor. |
| `--rcvbuf <bytes>` | `1048576` | Tamaño del buffer del socket UDP. |
| `--ring-slots <n>` | `4096` | Slots del anillo de paquetes. |
| `--net-stats` | desactivado | Muestra estadísticas de red cada 2 s. |
| `--raw` | desactivado | Modo altavoces: sin EQ, PLC ni corrección de deriva. |
| `--eq <preset\|ruta>` | sin EQ | Preset (`flat`, `voz`, `podcast`, `musica`, `graves`, `agudos`) o JSON. |
| `--eq-preamp <dB>` | — | Ajusta el preamp del EQ. |
| `--no-eq` | desactivado | Desactiva el EQ aunque se pase `--eq`. |

### Ejemplos

```powershell
# Receptor básico en el puerto por defecto
.\micstream-cli.exe --password "tu-clave"

# Salida concreta, EQ y estadísticas de red
.\micstream-cli.exe --port 5004 --password "tu-clave" `
  --device "CABLE Input" --eq podcast --net-stats

# EQ desde un archivo y preamp manual
.\micstream-cli.exe --password "tu-clave" --eq .\mi_eq.json --eq-preamp -3

# Modo altavoces (sin procesado) y sin feedback
.\micstream-cli.exe --password "tu-clave" --raw --no-feedback
```

`Ctrl+C` detiene la sesión. La línea de estado muestra, entre otros:

- `recibidos` y paquetes por segundo,
- `auth_errors` (contraseña/paquetes inválidos),
- `perdidos`, `dup`, `underruns`, `oculto` (PLC),
- `buffer/jitter`, `loss` en puntos base,
- latencia `sent_ms` (min/avg/max),
- `speed`/`deriva` en ppm.

Si el dispositivo de salida no aparece, usa el nombre exacto que muestra la GUI
o un fragmento único (por ejemplo `CABLE`).

---

## Android

Descarga `MicStream-v0.1.0.apk` desde
[Releases](https://github.com/JFDomChav/micstream/releases) e instálalo en el
móvil (permitiendo instalar desde el navegador/archivo):

1. Abre la app, crea un **perfil** con IP, puerto y contraseña del PC.
2. Elige **Económico**, **Equilibrado** o **Máxima**.
3. Pulsa **Transmitir**. El estado cambia a **En vivo** y aparece la
   notificación persistente.

La app recuerda el último perfil, bloquea la conexión mientras transmite y
muestra envíos, RTT y pérdida una vez por segundo. No hay Drive, ni
espectrograma, ni barras animadas en bucle.

Permisos: micrófono y notificaciones (Android 13+). El servicio en primer plano
mantiene la transmisión con la pantalla apagada.

---

## Estructura del repositorio

```text
Android/                 Emisor Android (Kotlin, Gradle)
PC-Rust/                 Receptor de escritorio (Rust)
  crates/micstream-core/   Núcleo: protocolo, red, DSP, audio, sesión
  crates/micstream-app/    GUI Slint, overlay, bandeja, perfiles, EQ
  crates/micstream-cli/    Receptor de línea de comandos
logo/                    Logo y símbolo (PNG/SVG)
README.md                Este documento
```

---

## Solución de problemas

| Síntoma | Qué revisar |
|---|---|
| No suena nada | Misma red, contraseña idéntica, puerto 5004, Firewall de Windows, app Android transmitiendo. |
| `auth_errors` sube | La contraseña no coincide en el móvil y el PC. |
| Sonido entrecortado | Wi-Fi congestionada; sube `--buffer-packets` a 4–6 o usa 5 GHz. |
| Latencia alta | Usa Opus Económico/Equilibrado, baja el buffer y evita redes saturadas. Opus añade ~15–20 ms. |
| No aparece el micrófono en OBS/Discord | Selecciona `CABLE Output` como entrada; comprueba que MicStream reproduce en `CABLE Input`. |
| El overlay no recibe clics | Activa **Editar posición**; fuera de ese modo es click-through por diseño. |
| Android no conecta | Algunos routers aíslan clientes (AP isolation); desactívalo o usa la misma subred. |

---

## Seguridad y privacidad

- El audio va cifrado con **AES-256-GCM**; la clave se deriva de la contraseña
  con PBKDF2-HMAC-SHA256 (100 000 iteraciones).
- No hay nube, cuentas ni telemetría: todo se queda en la LAN.
- La contraseña se guarda en texto plano en `profiles.db` (base local de la
  app). No compartas esa carpeta.
- El receptor no está pensado para exponerse a Internet; úsalo en una red de
  confianza.
- Los datos locales (`profiles.db`, `last_session.json`, `overlay_config.json`,
  `eq_config.json`, logs) están excluidos del repositorio por `.gitignore`.

---

## Limitaciones conocidas

- **Probado solo con VB-Cable**. Otras entradas virtuales no están validadas.
- Receptor **solo Windows** (GUI Win32 + WASAPI). No hay cliente macOS/Linux.
- No hay versión iOS.
- No hay reproducción de archivos ni integración con Drive; el emisor transmite
  el micrófono.
- El `.exe` es portable y no está firmado; no hay instalador.
- La calidad del enlace depende de la Wi-Fi: es UDP en tiempo real, sin
  retransmisión (la redundancia automática ayuda, pero no garantiza entrega).

---

## Licencia

El código propio de MicStream es **MIT**; consulta [`LICENSE`](LICENSE).

El receptor de PC usa **Slint** bajo la licencia *Slint Royalty-free Desktop,
Mobile, and Web Applications License 2.0*; la atribución se muestra con el badge
“Made with Slint” en este README y en las notas de release. El resto de
componentes de terceros se detalla en [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
