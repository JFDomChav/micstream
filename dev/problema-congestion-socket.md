# Congestión del socket — `send()` tarda más de lo que debería

> `send_avg_ms` y `send_max_ms` miden cuánto tarda cada envío UDP. Si suben a
> decenas o cientos de milisegundos, el audio se está atascando en el socket, no
> en el micrófono ni en la red.

---

## Qué es

Enviar un datagrama UDP debería ser casi instantáneo: el kernel lo copia a un
buffer y devuelve el control. En una red sana, `send()` de un paquete de ~500 B
cuesta **decenas de microsegundos**.

Si esa cifra sube a milisegundos, o a cientos, el paquete no salió: **se quedó
esperando**. Y mientras el hilo de captura espera, el micrófono sigue llenando su
buffer. Cuando el retraso supera `chunkMs * 16 + 50` ms, el hardware descarta el
audio que se acumuló (ver [`problema-throttling.md`](problema-throttling.md),
regla 2).

Es decir: **la congestión del socket se convierte en pérdida de audio en el
micrófono**. No es un problema aislado del emisor.

---

## Qué provoca que `send()` tarde

### 1. Buffer de envío del kernel lleno

El kernel guarda los datagramas pendientes en un buffer por socket
(`SO_SNDBUF`). **El código nunca lo configura** (`UdpSender.kt:56-58` abre el
socket con `DatagramSocket()` a secas), así que se usa el valor por defecto del
sistema.

Cuando ese buffer se llena, `sendto()` **se bloquea** esperando espacio. No hay
descart silencioso en ese camino: el hilo sencillamente no avanza hasta que el driver de
red vacía un poco.

Esto es más probable de lo que parece con `musica`: 200 paquetes por segundo. Si
el buffer por defecto es pequeño (y en Android suele serlo, del orden de 100 KB)
y la red tarda en vaciarlo, la cola se satura.

### 2. Congestión real de la red

Los datagramas salen a la velocidad que la red permite, no a la que el
micrófono produce. Si no puede dar abasto, el buffer del kernel se llena y
ocurre el caso anterior.

| Preset | Paquetes/s | Bytes/paquete | Caudal |
|---|---|---|---|
| voz | 50 | 679 | 272 kbit/s |
| musica | **200** | 479 | **766 kbit/s** |
| opus | 50 | 160-570 | 90-190 kbit/s |

766 kbit/s no es mucho para un enlace, pero sí es mucho para un canal de 2.4 GHz
ya ocupado: en un apartamento con varios WiFi, la contención de canal pesa más
que el caudal.

### 3. WiFi en modo de ahorro

El driver de WiFi de Android entra en **powersave** cuando detecta tráfico
irregular, para ahorrar batería. En ese modo el radio pasa a un duty cycle más
bajo y la latencia de salida se dispara, aunque el enlace esté libre.

**Mitigación ya implementada:** `WifiManager.WIFI_MODE_FULL_HIGH_PERF` en
`StreamingEngine.kt:114`. Mantener el enlace ativo tiene un coste de batería
explícito: es un intercambio consciente, no gratuito.

### 4. Coste fijo por paquete, multiplicado por la tasa

Cada paquete paga un coste que **no depende de su tamaño**:

* **39 B de sobrecarga** (23 de cabecera + 16 de tag GCM). Con `musica` a 5 ms son
  39 B sobre 479 B: el **8 % del tráfico es cabecera**.
* `DatagramPacket` — un objeto Java nuevo por envío (`UdpSender.kt:72`).
* **`Cipher.getInstance("AES/GCM/NoPadding")` por paquete** (`PacketBuilder.kt:90`).
  Esta llamada atraviesa la cadena de proveedores de Android (`Conscrypt`,
  `AndroidOpenSSL`) y cuesta decenas de microsegundos. A 200 paquetes/s son 200
  búsquedas de proveedor por segundo, en el hilo `URGENT_AUDIO`.
* `SecretKeySpec` y `GCMParameterSpec` nuevos por paquete.

Todo esto ocurre **antes** del `send()` y dentro del hilo de captura, así que se
suma al tiempo de captura, no al de envío.

### 5. La redundancia se retroalimenta

Cuando la pérdida supera el 2 % (`DUPLICATE_THRESHOLD_BP = 200`), el emisor
empieza a **reenviar el frame anterior** en cada envío (`UdpSender.kt:76-84`). Eso
duplica el número de datagramas.

Pero la pérdida alta casi siempre **es** congestión. Entonces:

```
red congestionada → pérdida > 2 % → se activa la redundancia
        ↑                                      │
        └──── se duplica el tráfico ───────────┘
```

Es un ciclo de refuerzo positivo: la cura empeora la enfermedad. En `musica` con
redundancia activa el caudal pasa de 766 a **1533 kbit/s** y 200 a 400 paquetes/s.

Peor: el interruptor no tiene histéresis (`UdpSender.kt:119` es un `>=` simple). En
una red marginal, la pérdida oscila alrededor del 2 % y la redundancia se enciende
y apaga cada segundo, con un segundo de retraso en cada dirección (el intervalo
del feedback).

### 6. `dequeueInputBuffer(10_000)` — no es el socket, pero se confunde

En el preset `opus`, `OpusEncoder.feed()` llama `c.dequeueInputBuffer(10_000)`
(`OpusEncoder.kt:67`): espera hasta **10 ms** a que MediaCodec libere un buffer de
entrada.

Si no hay buffer libre, el hilo de captura **se congela hasta 10 ms**. No es
congestión de red, pero produce exactamente el mismo síntoma observable: el audio
se emite a ráfagas. Para distinguirlas, `send_avg_ms` sigue bajo y `recv_rate`
titila.

---

## Un fallo relacionado: el hilo de captura muere en silencio

`UdpSender.send()` mide la duración del envío en un `finally`, pero **no captura
ninguna excepción**:

```kotlin
try {
    sock.send(datagram)
    ...
} finally {
    stats.recordSend((System.nanoTime() - t0) / 1000)
}
```

Ni `StreamingEngine` ni `AudioCapturer.readLoop` la capturan tampoco. Una
`SocketException` típica — `ENETUNREACH` cuando cambia la ruta, el PC apaga el
WiFi, un firewall responde con ICMP unreachable — **propaga la excepción y mata el
hilo de captura**.

El resultado es el peor posible: el servicio sigue en primer plano, la
notificación sigue diciendo "La aplicación está transmitiendo audio", `StreamState`
sigue en `STREAMING`… y no se envía absolutamente nada. El usuario no ve ningún
error; solo silencio, indefinidamente.

**Arreglo:** envolver `send()` en un `catch (IOException)` que cuente el fallo,
mantenga el motor vivo y reintente la resolución de la dirección.

---

## Cómo se diagnostica

| Métrica | Dónde | Qué ver |
|---|---|---|
| `send_avg_ms` | Celular (`MainActivity`) | **Sube**: el coste medio del envío. Si baja de 1 ms, el socket no es el problema. |
| `send_max_ms` | Celular | **Picos grandes y aislados**: una pausa de red puntual. Un valor alto constante es congestión sostenida. |
| `fb_rtt_avg_ms` | Celular | **Sube**: acumulación en la ruta de envío o de recepción. Incluye el intervalo de 1 s del feedback, así que es tendencia, no valor. |
| `fb_interval_ms` | Celular | Debe rondar 1000 ms. Si crece, el problema está en el receptor o en la red. |
| `loss_bp` | Celular y PC | **Sube** con `send_avg_ms` alto → congestión. |
| `Duplicando` | Celular | Si está activo y `loss_bp` está en 1-3 %, estás en el ciclo de refuerzo del punto 5. |

**Diagnóstico diferencial:**

| `send_avg_ms` | `loss_bp` | `recv_rate` | Diagnóstico |
|---|---|---|---|
| Normal | Normal | 50/s | Todo sano. |
| Normal | Alto | Bajo | Pérdida en la red, no en el socket. → throttling o interferencia WiFi |
| **Alto** | **Alto** | Bajo | **Este documento.** Congestión de socket + red. |
| Normal | Normal | Bajo | → [`throttling`](problema-throttling.md): el hilo no corre, no envía. |

---

## Qué se puede hacer

1. **Agrupar audio en paquetes más grandes.** Es la palanca más directa: pasar
   `musica` de 5 ms a 20 ms por paquete baja de 200 a 50 `send()`/s, y con ello
   las 200 búsquedas de proveedor, los 200 `DatagramPacket` y los 7800 B/s de
   cabecera. El mismo audio, la mitad de llamadas al socket. A cambio, el audio
   espera más dentro del emisor antes de salir (~10 ms de media).
2. **Reutilizar la instancia de `Cipher`.** Crear el `Cipher` una vez y
   re-inicializarlo con `init()` por paquete elimina la búsqueda de proveedor.
   Es la corrección más barata y sin efectos secundarios.
3. **Histéresis en la redundancia**, y un techo de tiempo: activar al 3 % y
   desactivar al 1 %, para que no oscile.
4. **Sacar el cifrado y el envío del hilo de captura** con un hilo dedicado y un
   traspaso acotado. Es la solución de fondo si `send_avg_ms` sigue alto con
   paquetes grandes. Exige decidir qué hacer cuando el consumidor va más lento,
   porque rompe la invariante de "nunca descartar audio".

---

## Resumen

| | |
|---|---|
| **Qué es** | El envío UDP se bloquea esperando espacio o ancho de banda. |
| **Qué provoca** | Buffer del kernel lleno, red congestionada, WiFi en ahorro, coste fijo por paquete, redundancia que se retroalimenta. |
| **Por qué importa** | El atasco se propaga al hilo de captura y se convierte en pérdida de audio en el micrófono. |
| **Firma** | `send_avg_ms` y `send_max_ms` altos, con `loss_bp` alto. |
| **Arreglo barato** | Reutilizar el `Cipher`; agrandar los paquetes. |
| **Arreglo de fondo** | Hilo de envío dedicado (rompe la invariante de no-descartar: hay que decidir la política de desborde). |
| **Fallo relacionado** | `send()` no captura `IOException` → el hilo de captura muere en silencio. |

Continúa en: [`problema-throttling.md`](problema-throttling.md) ·
[`problema-deriva-reloj.md`](problema-deriva-reloj.md)