# Migración MicStream a Rust — TODO por fases

## Fase 0 — Entorno y viabilidad
- [x] Dockerfile con Rust, mingw-w64, libopus (Linux y Windows) y ALSA
- [x] docker-compose con volúmenes para target/cargo
- [x] Smoke test de eframe + cpal + windows-sys + rusqlite para Windows GNU
- [x] Generar fixtures dorados desde el Python actual (protocolo, resampler, Opus)

## Fase 1 — Núcleo: protocolo, cifrado, anillo y jitter
- [x] `protocol` v1/v2, PBKDF2, AES-GCM, feedback
- [x] `packet_ring` SPSC con estadísticas
- [x] `jitter` de ventana fija con dedup y pérdida
- [x] Tests portados + vectores de referencia cross-language

## Fase 2 — DSP y pipeline
- [x] Resampler polifásico (paridad exacta con la DLL)
- [x] Espectro FFT
- [x] PLC y empalme de silencios
- [x] Pipeline (fill, underruns, ppm, raw, latencia)
- [x] Ecualizador de 10 bandas (núcleo, control en vivo, UI y CLI)
- [x] Tests unitarios + referencia + loopback

## Fase 3 — Red, worker y CLI
- [x] Socket UDP + hilo de red + anillo
- [x] Worker de descifrado + anillo de paquetes
- [x] Feedback `MSFB`
- [x] CLI con las mismas opciones
- [x] Loopback y pruebas de estrés

## Fase 4 — Audio
- [x] Enumeración y detección VB-Cable
- [x] Salida cpal (i16/f32, mono/estéreo)
- [x] Captura VB-Cable y sonda de latencia
- [x] Callback sin locks
- [ ] Pruebas de audio real (usuario)

## Fase 5 — GUI principal
- [x] Shell eframe, estilos y layout
- [x] Conexión/perfiles SQLite
- [x] Medidores y estadísticas
- [x] Iniciar/detener, modo altavoces, errores
- [ ] Pruebas de UI (usuario)

## Fase 6 — Overlay y bandeja
- [x] Ventana GDI layered, click-through, topmost
- [x] Espectrograma, opacidad, ancho, orientación, arrastre
- [x] Bandeja Win32 y cerrar-a-bandeja
- [ ] Pruebas de UI (usuario)

## Fase 7 — Empaquetado y QA
- [x] Autodiagnóstico y logs
- [x] Build Windows release y dist/
- [x] README y scripts de build/test
- [ ] Soak y aceptación final (usuario)
