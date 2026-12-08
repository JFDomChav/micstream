# MicStream Rust — receptor PC

Reimplementación completa del receptor de `PC/` en Rust, **sin Python, sin
PyInstaller y sin DLL nativa**. Incluye el núcleo de red/DSP y la GUI nativa
(egui/eframe) con overlay y bandeja Win32.

> **Add-ons fuera de alcance:** no se migraron el monitor de salida ni el tono
> pYIN. Todo lo demás del receptor está implementado.

## Estado

- Protocolo v1/v2, PBKDF2, AES-256-GCM y feedback: **paridad byte a byte** con
  la implementación Python (test de referencia).
- Remuestreador polifásico: **paridad exacta** con la DLL C original.
- Anillo SPSC, jitter, PLC, pipeline, Opus, UDP, perfiles SQLite, overlay y
  bandeja.
- GUI: paridad funcional con la ventana principal, sin el menú de add-ons.
- Tests automáticos: 63 unitarios + 1 de no-asignación en el EQ + 2 de
  referencia + 1 loopback completo.
- CLI probado en Windows con VB-Cable y `send_tone.py`: 802 paquetes, 0
  pérdidas, 0 underruns mientras el emisor está activo.
- Pruebas de UI/audio real desde el móvil: pendientes de la persona usuaria.

## Binarios

En `dist/`:

- `MicStream.exe` — GUI (subsistema Windows, sin consola).
- `micstream-cli.exe` — receptor por línea de comandos.

No necesitan Python, gcc ni DLLs adicionales. Solo usan DLLs del sistema
(kernel32, user32, gdi32, shell32, ws2_32, etc.). WebView2 **no** es necesario.

## Uso

```powershell
.\dist\MicStream.exe
```

- Escribe la IP del PC en el celular Android (la app muestra la IP).
- Contraseña y puerto compartidos con el móvil.
- El dispositivo de salida por defecto es VB-Cable (`CABLE Input`).
- Cerrar la ventana la oculta a la bandeja; el menú de bandeja permite abrirla,
  traer el overlay arriba, activar el modo personalización o salir.
- El overlay se puede arrastrar en modo personalización; el engranaje abre los
  ajustes de opacidad/ancho/orientación.
- El botón **Ecualizador** abre un EQ gráfico de 10 bandas con presets, preamp,
  auto-headroom y curva en vivo. Los cambios se aplican sin reiniciar la sesión.
  En modo Altavoces (`raw`) el EQ queda desactivado, igual que el PLC y la
  corrección de deriva.

CLI:

```powershell
.\dist\micstream-cli.exe --port 5004 --password tu-clave
```

Opciones equivalentes a la versión Python: `--device`, `--output-rate`,
`--blocksize-ms`, `--buffer-packets`, `--max-buffer-packets`, `--no-feedback`,
`--rcvbuf`, `--ring-slots`, `--net-stats`, `--raw`.

EQ desde la CLI:

```powershell
.\dist\micstream-cli.exe --password tu-clave --eq voz
.\dist\micstream-cli.exe --password tu-clave --eq musica --eq-preamp -3
.\dist\micstream-cli.exe --password tu-clave --eq .\mi_eq.json
```

Presets: `flat`, `voz`, `podcast`, `musica`, `graves`, `agudos`; también acepta
la ruta de un `eq_config.json`.

Autodiagnóstico:

```powershell
.\dist\MicStream.exe --selfcheck
.\dist\MicStream.exe --selfcheck-quiet   # solo escribe el informe
```

Escribe `micstream_selfcheck.txt`, `micstream.log`, `profiles.db`,
`overlay_config.json` y `eq_config.json` junto al `.exe` (o en
`%APPDATA%\MicStream` si la carpeta no es escribible).

## Compilar y testear (solo Docker)

Requisitos en la máquina: Docker Desktop. **No hace falta instalar Rust,
mingw-w64 ni libopus en el host.**

```powershell
cd PC-Rust
docker compose build
docker compose run --rm dev bash /src/docker/test.sh
```

El build produce los `.exe` en `dist/`. Los artefactos intermedios viven en
volúmenes Docker (`build-target`, `cargo-registry`), no en el host.

Solo compilar:

```powershell
docker compose run --rm dev bash /src/docker/build.sh
```

## Arquitectura

| Capa | Implementación |
|---|---|
| Protocolo/cifrado | `micstream-core/src/protocol.rs` (AES-GCM, PBKDF2, v1/v2, feedback) |
| Anillo de red | `ring.rs` — SPSC sin locks, slots de 2 KB, 4096 por defecto |
| Jitter/dedup/pérdida | `jitter.rs` — ventana fija sin asignaciones en el camino caliente |
| Descifrado | `worker.rs` — hilo de trabajo → anillo de paquetes descifrados |
| DSP | `resample.rs`, `plc.rs`, `spectrum.rs`, `eq.rs` |
| Pipeline | `pipeline.rs` — fill adaptativo, underruns, PLC, ppm, raw, EQ, latencia |
| Audio | `audio/` — cpal (WASAPI en Windows), VB-Cable, captura de diagnóstico |
| Sesión | `session.rs` — red + worker + stream + métricas |
| GUI | `micstream-app/src/app.rs` — eframe/egui |
| Overlay/bandeja | `micstream-app/src/native.rs` — hilo Win32 + GDI layered + Shell_NotifyIcon |

En el callback de audio solo se consume el anillo de paquetes descifrados, se
decodifica Opus, se remuestrea, se aplica PLC/deriva y se escribe la salida. El
jitter se ordena en el callback sobre una ventana fija; no hay locks. El colchón
de arranque se dimensiona con el tamaño **real** del callback: cpal/WASAPI en
este equipo entrega bloques de ~10–22 ms aunque se pidan 5 ms, y el pipeline lo
detecta en el primer callback para no quedarse corto.

### Declick

- **Crossfade lineal de 10 ms** al recortar el búfer de salida por deriva. Ya no
  se tiran muestras en seco: el primer tramo se mezcla con el que entra.
- **Fade-in y fade-out de 5 ms** al abrir y cerrar el stream, con una rampa
  coseno precalculada.
- **DC blocker de 20 Hz** (paso-alto de un polo) para eliminar la continua y los
  «pops» graves que deja cualquier escalón que se cuele.

Las tres etapas usan tablas precalculadas, no asignan memoria en el callback y
cuestan una fracción de punto porcentual de CPU.

### Ecualizador

`eq.rs` implementa un EQ gráfico de 10 bandas ISO (31 Hz–16 kHz) con biquads
RBJ peaking en cascada. El orden por muestra es: DC blocker → EQ → fades.

- Coeficientes calculados en `f64` y estado en `f32` (forma directa II
  transpuesta), para no perder precisión en las bandas graves.
- Sin asignaciones, locks, divisiones ni funciones trascendentes por muestra.
  Los coeficientes se recalculan solo cuando la UI publica un cambio.
- `EqControl` comparte la configuración con la UI mediante atómicos y una
  `generation`; el callback copia los valores nuevos una vez por bloque.
- Cambios de ganancia con crossfade de 12 ms para evitar clics; el estado se
  resetea en silencio total para no caer en denormales.
- Preamp y auto-headroom calculado sobre la curva compuesta, con clamp final a
  `i16`. En `raw` el EQ se salta por completo.
- El test `tests/eq_alloc.rs` verifica con un allocator contador que
  `EqProcessor::process` no asigna memoria.

## Diferencias conocidas

- **WASAPI solamente** (cpal). La versión Python caía a WDM-KS/DirectSound/MME;
  aquí, si WASAPI falla, se prueban otros dispositivos de salida, no otros host
  APIs.
- **Sin add-ons**: no hay monitor de salida ni widget de tono.
- La GUI es una primera implementación nativa; el pulido visual y las pruebas
  de interacción quedan para la validación manual.
- El `.exe` es portable; no hay instalador ni firma de código.

## Privacidad y datos

- `profiles.db` mantiene el mismo esquema y guarda la contraseña en texto plano,
  igual que antes.
- `overlay_config.json` mantiene las claves `x`, `y`, `opacity`, `orientation`,
  `width`.
- `eq_config.json` guarda `enabled`, `preamp_db`, `q` y `gains_db` (10 bandas).
  No modifica el esquema de `profiles.db`.
- `micstream.log` registra eventos y errores.
