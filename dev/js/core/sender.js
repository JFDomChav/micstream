/* =========================================================================
 * MicStream · dev/core/sender.js
 * -------------------------------------------------------------------------
 * Puerto del lado emisor (Android):
 *   AudioCapturer.kt  — cadencia programada, acumulación de lecturas
 *                        parciales, guardado anti-retraso, reanclaje.
 *   OpusEncoder.kt    — acumulador de PCM → frames de 1920 B, tope de
 *                        backlog de 20 frames, NUNCA descarta audio.
 *   TripleBuffer      — búfer de 3 ranuras en ciclo: se graba en la 1,
 *                        luego la 2, luego la 3 y se vuelve a la 1; cada
 *                        ranura llena se convierte en un paquete.
 *   PacketBuilder.kt  — cabecera v2 (23 B) + AES-GCM con la cabecera como AAD.
 *   UdpSender.kt      — dos sockets, redundancia entre frames, hilo de
 *                        feedback, medición de RTT y de duración de envío.
 *   SenderStats.kt    — contadores ysnapshot.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const P = MS.Protocol;

  const MAX_BACKLOG_FRAMES = 20;      // OpusEncoder.kt:120
  const TRIPLE_SLOTS = 3;              // ranuras del búfer triple del emisor

  /** SenderStats.kt */
  class SenderStats {
    constructor() { this.reset(); }
    reset() {
      this.sendCount = 0;
      this.sendUsTotal = 0;
      this.sendUsMax = 0;
      this.fbCount = 0;
      this.fbRttUsTotal = 0;
      this.fbRttUsMax = 0;
      this.lastFbIntervalMs = 0;
      this.lossBp = 0;
      this.duplicating = false;
    }
    recordSend(us) {
      this.sendCount++;
      this.sendUsTotal += us;
      if (us > this.sendUsMax) this.sendUsMax = us;
    }
    recordFeedback(rttUs, lossBp, intervalMs) {
      this.fbCount++;
      this.fbRttUsTotal += rttUs;
      if (rttUs > this.fbRttUsMax) this.fbRttUsMax = rttUs;
      this.lossBp = lossBp;
      this.lastFbIntervalMs = intervalMs;
    }
    snapshot() {
      return {
        sends: this.sendCount,
        send_avg_ms: this.sendCount ? this.sendUsTotal / this.sendCount / 1000 : 0,
        send_max_ms: this.sendUsMax / 1000,
        fb_recv: this.fbCount,
        fb_rtt_avg_ms: this.fbCount ? this.fbRttUsTotal / this.fbCount / 1000 : 0,
        fb_rtt_max_ms: this.fbRttUsMax / 1000,
        fb_interval_ms: Math.round(this.lastFbIntervalMs),
        loss_bp: this.lossBp,
        duplicating: this.duplicating,
      };
    }
  }

  /* ===================================================================== *
   * TripleBuffer — el búfer de tres partes del emisor
   * ---------------------------------------------------------------------
   * Tres ranuras idénticas. La captura va entrando en la ranura 1, cuando
   * la 1 se llena se convierte en el paquete que sale por el socket; luego
   * se sigue escribiendo en la 2, después en la 3 y al terminar la 3 el
   * puntero vuelve a la 1: el ciclo se repite indefinidamente.
   *
   *   escribir →  [ 1 ][ 2 ][ 3 ]  →cyclic→  [ 1 ][ 2 ][ 3 ]  → …
   *                    ▲    ▲   ▲
   *              llena  llena llena ⇒ una por cada paquete emitido
   *
   * Ninguna ranura se sobrescribe mientras se está llenando: cada una se
   * sella al completarse y se devuelve vacía para el siguiente ciclo.
   * ===================================================================== */
  class TripleBuffer {
    /**
     * @param {number} rate             tasa del preset (Hz)
     * @param {number} capacitySamples  muestras que caben en una ranura
     * @param {(samples, captureMs, slot) => void} onSeal
     */
    constructor(rate, capacitySamples, onSeal) {
      this.rate = rate;
      this.capacity = Math.max(1, capacitySamples | 0);
      this.onSeal = onSeal;
      this.slots = [];
      for (let i = 0; i < TRIPLE_SLOTS; i++) this.slots.push(new Int16Array(this.capacity));
      this.fills = new Int32Array(TRIPLE_SLOTS);        // muestras escritas en cada ranura
      this.sealedAt = new Float64Array(TRIPLE_SLOTS).fill(-1);
      this.writeIndex = 0;                             // ranura 1 = donde se graba ahora
      this.seals = 0;                                  // ranuras convertidas en paquete
      this.wraps = 0;                                  // vueltas 1 → 2 → 3 → 1
      this.sealLog = [];                               // historial corto para la vista
      this.closed = false;
    }

    /** Vuelca un trozo de captura en la ranura activa; sella las que se llenen. */
    write(chunk, captureMs, nowMs) {
      if (this.closed || !chunk || chunk.length === 0) return;
      let off = 0;
      while (off < chunk.length) {
        const i = this.writeIndex;
        const at = this.fills[i];
        const take = Math.min(this.capacity - at, chunk.length - off);
        this.slots[i].set(chunk.subarray(off, off + take), at);
        this.fills[i] = at + take;
        off += take;
        if (this.fills[i] === this.capacity) this._seal(i, captureMs, nowMs);
      }
    }

    /** Ranura llena ⇒ copia limpia, se vacía y el puntero salta a la siguiente. */
    _seal(i, captureMs, nowMs) {
      const samples = this.slots[i].slice(0, this.capacity);
      this.fills[i] = 0;
      this.sealedAt[i] = nowMs;
      this.seals++;
      this.writeIndex = (i + 1) % TRIPLE_SLOTS;
      if (this.writeIndex === 0) this.wraps++;
      this.sealLog.push({ slot: i, t: nowMs, samples: samples.length });
      if (this.sealLog.length > 64) this.sealLog.shift();
      this.onSeal(samples, captureMs, i);
    }

    /** Audio a medio acumular en la ranura activa, en ms. */
    get pendingMs() {
      return (this.fills[this.writeIndex] / this.rate) * 1000;
    }

    get pendingSamples() { return this.fills[this.writeIndex]; }

    snapshot(nowMs) {
      const slots = [];
      for (let i = 0; i < TRIPLE_SLOTS; i++) {
        slots.push({
          index: i,
          filled: this.fills[i],
          ratio: this.fills[i] / this.capacity,
          ms: (this.fills[i] / this.rate) * 1000,
          ageMs: this.sealedAt[i] < 0 ? Infinity : (nowMs || 0) - this.sealedAt[i],
        });
      }
      return {
        rate: this.rate,
        capacity: this.capacity,
        slots,
        writeIndex: this.writeIndex,
        pendingSamples: this.pendingSamples,
        pendingMs: this.pendingMs,
        seals: this.seals,
        wraps: this.wraps,
        sealLog: this.sealLog,
      };
    }

    close() {
      this.closed = true;
      this.fills.fill(0);
    }
  }

  /**
   * OpusEncoder — OpusEncoder.kt:46-101.
   * El frame ya le llega COMPLETO desde el búfer triple (20 ms / 1920 B), que
   * es quien acumula el PCM como lo hace el buffer de entrada de MediaCodec.
   * Aquí solo se modela la cola: si `feed()` devuelve false el frame espera
   * entero en el backlog, que nunca pasa de MAX_BACKLOG_FRAMES.
   */
  class OpusEncoder {
    constructor(preset, onFrame) {
      this.preset = preset;
      this.frameMs = preset.frameMs;
      // OpusEncoder.kt:24 — frameBytes en BYTES: 48000*1*2*20/1000 = 1920
      this.frameBytes = (preset.rate * preset.channels * 2 * preset.frameMs) / 1000;
      this.frameSamples = preset.rate * preset.frameMs / 1000;   // 960 muestras
      this.onFrame = onFrame;
      this.closed = false;
      this.backlog = [];             // frames esperando hueco en la cola
      this.backlogHighWater = 0;
      this.trims = 0;
      this.feedStalls = 0;
      this.inFrames = 0;
      this.queueFree = 4;            // buffers de entrada libres de MediaCodec
    }

    /** `queueInputBuffer` → `dequeueOutputBuffer`. */
    pushFrame(frame) {
      if (this.closed) return;
      this.inFrames++;
      if (this.queueFree <= 0) {     // feed() → false
        this.feedStalls++;
        this.backlog.push(frame);    // OpusEncoder.kt:52-58 — nunca se descarta audio
        this.capBacklog();
        return;
      }
      this.queueFree--;
      this.onFrame(frame);
      this.queueFree++;              // el callback de salida devuelve el buffer
    }

    capBacklog() {                                // OpusEncoder.kt:124-130
      while (this.backlog.length > MAX_BACKLOG_FRAMES) {
        this.backlog.shift();
        this.trims++;
      }
      if (this.backlog.length > this.backlogHighWater) this.backlogHighWater = this.backlog.length;
    }

    close() {
      this.closed = true;
      this.backlog.length = 0;
    }
  }

  /**
   * AudioCapturer — AudioCapturer.kt.
   * Se modela el hardware como una fuente de muestras a velocidad nominal
   * cuyo `read()` devuelve a veces lecturas parciales (de ahí el acumulador
   * `pending`), y con una fuente de "atraso de hilo" que provoca ráfagas.
   */
  class AudioCapturer {
    constructor(sampleRate, chunkBytes, onChunk) {
      this.sampleRate = sampleRate;
      this.chunkBytes = chunkBytes;
      this.onChunk = onChunk;
      this.chunkMs = Math.floor((chunkBytes / 2) * 1000 / sampleRate);
      // AudioCapturer.kt:152-153 — buffer = 16 chunks, nunca bajo el mínimo
      this.bufferBytes = Math.max(chunkBytes * 16, sampleRate * 2);
      this.pending = new Int16Array(chunkBytes / 2);
      this.pendingLen = 0;
      this.nextEmitMs = 0;
      this.maxLagMs = this.chunkMs * 16 + 50;      // AudioCapturer.kt:95
      this.reads = 0;
      this.chunks = 0;
      this.fragments = 0;      // lecturas que NO completaron un chunk
      this.resyncs = 0;
      this.bursts = 0;
      this.maxPending = 0;
    }

    /**
     * `readLoop` de una iteración. `senderClock` es el elapsedRealtime del
     * teléfono (puede ir más rápido o más lento que el del PC: es la deriva
     * de reloj que el controlador de velocidad del PC tiene que corregir).
     */
    step(senderClock, epochOffsetMs) {
      if (this.nextEmitMs > 0 && senderClock - this.nextEmitMs > this.maxLagMs) {
        this.nextEmitMs = senderClock;         // AudioCapturer.kt:98-101
        this.pendingLen = 0;
        this.resyncs++;
      }
      const rb = this.readBytes;
      if (!rb || rb.length === 0) return;
      this.readBytes = null;
      const half = this.chunkBytes / 2;        // muestras por chunk (mono int16)
      this.reads++;

      let off = 0;                             // AudioCapturer.kt:105-118
      while (off < rb.length) {
        const need = half - this.pendingLen;
        const take = Math.min(need, rb.length - off);
        this.pending.set(rb.subarray(off, off + take), this.pendingLen);
        off += take;
        this.pendingLen += take;
        if (this.pendingLen > this.maxPending) this.maxPending = this.pendingLen;
        if (this.pendingLen === half) {
          if (this.nextEmitMs === 0) this.nextEmitMs = senderClock;
          const captureMs = Math.round(epochOffsetMs + this.nextEmitMs);
          this.onChunk(this.pending.slice(), captureMs);
          this.pendingLen = 0;
          this.chunks++;
          this.nextEmitMs += this.chunkMs;
        } else if (off >= rb.length) {
          this.fragments++;                    // lectura parcial acumulada
        }
      }
    }

    /** Alimenta el búfer de lectura con los datos capturados. */
    supply(int16) { this.readBytes = int16; }
  }

  /**
   * StreamingEngine + UdpSender.
   * `emitPacket` recibe cada datagrama ya listo para salir a la red.
   */
  class StreamingEngine {
    /**
     * @param {string} presetName
     * @param {Uint8Array} key        clave AES de 32 B
     * @param {(packet, meta) => void} emitPacket
     */
    constructor(presetName, key, emitPacket) {
      const preset = P.PRESETS[presetName];
      this.presetName = presetName;
      this.preset = preset;
      this.key = key;
      this.emitPacket = emitPacket;

      this.chunkBytes = P.chunkBytes(preset);
      this.seq = 0;                                 // AtomicLong(0) — StreamingEngine.kt:26
      this.session = randomU32();                   // Crypto.newSession()
      this.fbPort = 0;                              // puerto efímero del fbSocket

      this.stats = new SenderStats();
      this.duplicate = false;                       // AtomicBoolean
      this.previousPacket = null;                   // UdpSender.kt:49
      this.seqSentUs = new Map();                   // ConcurrentHashMap
      this.lastFbUs = 0;

      this.decoderModel = null;                     // lo inyecta el orquestador
      this.signal = null;

      this.capturer = new AudioCapturer(preset.rate, this.chunkBytes, (chunkInt16, captureMs) => {
        this._onChunk(chunkInt16, captureMs);
      });

      // Búfer triple: 3 ranuras en ciclo. La captura va entrando en la ranura
      // activa; al llenarla se sella y ese bloque se convierte en el paquete.
      // Cada ranura guarda lo justo para un paquete: un frame de Opus de
      // 20 ms (960 muestras) o un chunk PCM.
      const packetSamples = preset.format === P.FORMAT_OPUS
        ? (preset.rate * preset.frameMs) / 1000
        : P.chunkSamples(preset);
      this.triple = new TripleBuffer(preset.rate, packetSamples, (samples, captureMs) => {
        this._onFrame(samples, captureMs);
      });

      if (preset.format === P.FORMAT_OPUS) {
        // StreamingEngine.kt:52-59 — el frame sellado entra en el codificador
        this.encoder = new OpusEncoder(preset, (frame) => {
          this._sendFrame(frame, this.lastCaptureMs);
        });
      } else {
        this.encoder = null;
      }

      this.lastCaptureMs = 0;
      this.packetsSent = 0;
      this.bytesSent = 0;
      this.redundantSends = 0;
      this.chunksEmitted = 0;
      this.chunkSamplesTotal = 0;
    }

    /** Reloj del móvil (el orquestador lo inyecta cada paso). */
    nowMs() {
      return (this.senderNowUs || performance.now() * 1000) / 1000;
    }

    _onChunk(chunkInt16, captureMs) {
      this.lastCaptureMs = captureMs;
      this.chunksEmitted++;
      this.chunkSamplesTotal += chunkInt16.length;
      if (this.signal) this.signal.onChunk(chunkInt16);
      // Todo lo que captura AudioRecord entra por la ranura activa del búfer
      // triple: startPcm — StreamingEngine.kt:80-88.
      this.triple.write(chunkInt16, captureMs, this.nowMs());
    }

    /** Ranura ya llena: a codificar (si toca) y a enviar como paquete. */
    _onFrame(samples, captureMs) {
      if (this.encoder) this.encoder.pushFrame(samples);
      else this._sendFrame(samples, captureMs);
    }

    _sendFrame(pcmInt16, captureMs) {
      const seqN = this.seq;
      this.seq = (this.seq + 1) >>> 0;
      this.currentFrame = pcmInt16;          // el "decoder" lo recuperará por seq
      const payloadBytes = this.encoder ? this.compress(pcmInt16) : int16ToBytes(pcmInt16);
      const { bytes } = P.buildPacketV2(this.key, {
        format: this.preset.format,
        sampleRate: this.preset.rate,
        seq: seqN,
        session: this.session,
        sentMs: captureMs,
        fbPort: this.fbPort,
        payload: payloadBytes,
      });
      this._send(bytes, seqN);
    }

    /** Para Opus devuelve el "frame comprimido" de tamaño modelado. */
    compress(pcmInt16) {
      if (!this.decoderModel) return int16ToBytes(pcmInt16);
      const n = this.decoderModel.frameBytes(pcmInt16);
      const out = new Uint8Array(n);
      for (let i = 0; i < n; i++) out[i] = pcmInt16[i % pcmInt16.length] & 0xff;
      return out;
    }

    /** UdpSender.send — UdpSender.kt:67-89 */
    _send(packet, seqN) {
      const t0 = performance.now() * 1000;               // coste real del envío
      const tStamp = this.senderNowUs || performance.now() * 1000;  // reloj del móvil
      this.seqSentUs.set(seqN >>> 0, tStamp);
      if (this.seqSentUs.size > 12000) this._pruneSeqMap();

      this.emitPacket(packet, {
        seq: seqN >>> 0,
        session: this.session,
        packet,
        packetBytes: packet.length,
        payloadBytes: packet.length - P.HEADER_V2_SIZE - P.TAG_SIZE,
        format: this.preset.format,
        sampleRate: this.preset.rate,
        frame: this.currentFrame,
        redundant: false,
      });
      this.packetsSent++;
      this.bytesSent += packet.length;

      // Redundancia ENTRE frames: reenvía el frame ANTERIOR (UdpSender.kt:81)
      if (this.duplicate && this.previousPacket !== null) {
        const prev = this.previousPacket;
        this.emitPacket(prev, {
          seq: this.previousSeq >>> 0,
          session: this.session,
          packet: prev,
          packetBytes: prev.length,
          payloadBytes: prev.length - P.HEADER_V2_SIZE - P.TAG_SIZE,
          format: this.preset.format,
          sampleRate: this.preset.rate,
          frame: this.previousFrame || null,
          redundant: true,
        });
        this.redundantSends++;
      }
      this.previousPacket = packet;
      this.previousSeq = seqN;
      this.previousFrame = this.currentFrame;
      this.stats.recordSend(performance.now() * 1000 - t0);
    }

    /** UdpSender.kt:137-144 */
    _pruneSeqMap() {
      const now = this.senderNowUs || performance.now() * 1000;
      const cutoff = now - 30_000_000;
      for (const [k, v] of this.seqSentUs) if (v < cutoff) this.seqSentUs.delete(k);
      if (this.seqSentUs.size > 12000) this.seqSentUs.clear();
    }

    /** Hilo "UdpFeedback" — UdpSender.kt:108-134 */
    onFeedback(fb, nowUs) {
      const interval = this.lastFbUs ? (nowUs - this.lastFbUs) / 1000 : 0;
      this.lastFbUs = nowUs;
      // DUPLICATE_THRESHOLD_BP = 200 → 2,00 % de pérdida
      this.duplicate = fb.lossBp >= 200;
      this.stats.duplicating = this.duplicate;
      const sentUs = this.seqSentUs.get(fb.echoSeq >>> 0);
      const rttUs = sentUs !== undefined && nowUs > sentUs ? nowUs - sentUs : 0;
      this.stats.recordFeedback(rttUs, fb.lossBp, interval);
    }

    close() {
      if (this.encoder) this.encoder.close();
      if (this.triple) this.triple.close();
      this.seqSentUs.clear();
      this.previousPacket = null;
    }
  }

  function int16ToBytes(i16) {
    const u8 = new Uint8Array(i16.length * 2);
    const dv = new DataView(u8.buffer);
    for (let i = 0; i < i16.length; i++) dv.setInt16(i * 2, i16[i], true); // little-endian
    return u8;
  }

  function randomU32() {
    const a = new Uint8Array(4);
    if (root.crypto && root.crypto.getRandomValues) root.crypto.getRandomValues(a);
    else for (let i = 0; i < 4; i++) a[i] = (Math.random() * 256) | 0;
    return ((a[0] << 24) | (a[1] << 16) | (a[2] << 8) | a[3]) >>> 0;
  }

  MS.Sender = { StreamingEngine, OpusEncoder, AudioCapturer, SenderStats, TripleBuffer, MAX_BACKLOG_FRAMES, TRIPLE_SLOTS };
})(typeof window !== 'undefined' ? window : globalThis);