# AGENTS.md

## Principio rector: optimization-first

Este proyecto es **optimization-first**. La prioridad máxima, por encima de
cualquier otra consideración, es que sea **rápido** y que **consuma lo mínimo
posible** (CPU, RAM, red, batería y wakeups).

Orden de prioridades cuando haya conflicto:

1. **Rendimiento y consumo.** Menos ciclos, menos memoria, menos copias, menos
   trabajo periódico.
2. **Correctitud y compatibilidad.** El protocolo y el remuestreador tienen
   paridad byte a byte con la implementación de referencia.
3. **Legibilidad y comodidad de desarrollo.**

Una decisión que mejore la calidad de audio, la robustez o la limpieza del
código, pero que cueste CPU de forma medible en el camino caliente, **solo se
acepta si el coste es O(eventos) y no O(muestras)**, si no asigna memoria en
tiempo real y si se justifica con una medición antes/después.

## Reglas duras

### Callback de audio (tiempo real)

Aplica a `pipeline.rs`, `plc.rs`, `resample.rs`, `audio/output.rs` y al cierre
de `session.rs`.

- **Cero asignaciones de heap.** Nada de `Vec::new`, `with_capacity`, `to_vec`,
  `collect`, `resize`, `VecDeque::from`, `String`, `format!` ni `Box`.
- **Cero locks, I/O, logs, syscalls o panics** en el callback.
- Usar buffers preasignados, slices, `copy_from_slice`, `extend_from_slice` y
  `make_contiguous`; reutilizar el scratch, no recrearlo.
- El coste por callback debe ser **O(muestras del bloque)**. Un O(n²) solo se
  admite en eventos raros y acotados (p. ej. construir el stream del PLC en una
  pérdida), nunca por muestra ni por paquete.

### Procesamiento DSP

- Nada de `sin`, `cos`, `pow`, `sqrt` ni divisiones por muestra: tablas
  precalculadas o recurrencias.
- `f32` para el camino caliente. La excepción es el remuestreador, que usa
  `f64` por paridad con la DLL C: no cambiar su precisión sin actualizar los
  tests de referencia.
- Preferir procesar en sitio (`&mut [i16]`) sobre devolver `Vec<i16>` nuevos.
- Evitar copias intermedias: decodificar a scratch, remuestrear a un buffer
  reutilizado y volcar por slice.

### Red y memoria

- Reutilizar el buffer de paquete en el hilo de red; no asignar por paquete.
- Los anillos y el jitter son de ventana fija por diseño: mantenerlos así.
- Nada de hilos, timers, handlers ni canales nuevos si el trabajo puede vivir en
  un hilo ya existente.
- **Prohibido el busy-wait.** Esperas siempre con timeout o por evento.

### Android

- El hilo de captura y el de decodificación de archivo no deben asignar por
  chunk; reutilizar `ByteArray`/`ShortArray` y evitar `copyOf()` en el bucle.
- No añadir trabajo al hilo de audio para "mejorar" la UI o las estadísticas.

### Consumo en reposo

- Sin audio no debe haber trabajo periódico: nada de tickers, polling ni
  refrescos a intervalos fijos. El receptor debe quedar dormido esperando red o
  un evento.

## Metas de rendimiento

- Reproducción: el callback de audio debe ser un porcentaje ínfimo de un núcleo
  (< 1–2 %) y no debe asignar memoria.
- Reposo: CPU ~0 % y sin wakeups propios.
- Memoria: sin crecimiento por paquete, por segundo ni por sesión.

Son objetivos de diseño, no números medidos: si un cambio los pone en duda, hay
que medirlo.

## Verificación obligatoria

- Compilar y testear en **release** (`[profile.release]` ya usa `opt-level = 3`,
  `lto = "thin"`):

  ```powershell
  cd PC-Rust
  docker compose run --rm dev bash /src/docker/test.sh
  ```

- Comparar antes/después con los contadores existentes (`underruns`,
  `latency_resets`, `dropped`, `concealed_frames`, `speed_ppm`) y con el test de
  loopback. "Se siente más rápido" no es una medición.
- No romper la paridad de protocolo (PBKDF2, AES-256-GCM, v1/v2) ni la del
  remuestreador con la DLL C.
- No cambiar el esquema de `profiles.db` ni las claves de `overlay_config.json`
  sin migración.

## Checklist antes de cerrar un cambio

- [ ] ¿Añade asignaciones en el callback de audio?
- [ ] ¿Añade trabajo periódico cuando no hay audio?
- [ ] ¿Convierte un O(n) en O(n²) o añade copias evitables?
- [ ] ¿Introduce `sin/cos/sqrt` o divisiones por muestra?
- [ ] ¿Está medido en release?
- [ ] ¿Pasan los tests y el loopback?

## Mapa del repositorio

| Ruta | Contenido |
|---|---|
| `Android/` | Emisor Android (Kotlin): captura, Opus, cifrado y UDP. |
| `PC/` | Implementación original del receptor (Python + DLL nativa). |
| `PC-Rust/` | Receptor actual en Rust: núcleo, CLI y GUI egui. |
| `dev/` | Notas de diseño y diagnósticos de problemas. |

En `PC-Rust/`, el camino caliente está en `crates/micstream-core/src/`:
`pipeline.rs`, `jitter.rs`, `resample.rs`, `plc.rs`, `ring.rs`, `worker.rs`,
`audio/output.rs` y `session.rs`.
