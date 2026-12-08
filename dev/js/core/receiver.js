/* =========================================================================
 * MicStream · dev/core/receiver.js
 * -------------------------------------------------------------------------
 * Puerto literal de PC/jitter_buffer.py + PC/pipeline.py.
 * Todas las constantes, fórmulas y orden de operaciones están copiados de las
 * fuentes; los comentarios remiten al archivo y la línea original.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const P = MS.Protocol;
  const DSP = MS.DSP;

  const FORMAT_OPUS = P.FORMAT_OPUS;

  /* --- constantes: pipeline.py:50-71 --- */
  const DEFAULTS = {
    initialFill: 3,            // pipeline.py:51  (~60 ms con paquetes de 20 ms)
    maxFill: 5,                // pipeline.py:52  (~100 ms)
    capacity: 64,              // pipeline.py:53
    activeTimeout: 1.0,        // pipeline.py:54
    tuneIntervalS: 0.5,        // pipeline.py:55
    tuneStepPpm: 25,           // pipeline.py:56
    stableTime: 5.0,           // pipeline.py:57
    MAX_SPEED_PPM: 1000,       // pipeline.py:58  (±0,1 % ≈ 1,7 cents)
    DRIFT_FF_ALPHA: 0.03,      // pipeline.py:60  (~16 s)
    LEVEL_ALPHA: 0.15,         // pipeline.py:61
    DRIFT_DEAD_ZONE: 1.0,      // pipeline.py:62
    MAX_TUNE_DELTA_PPM: 20,    // pipeline.py:63
    OUTPUT_BUFFER_MAX_MS: 40,  // pipeline.py:64
    maxPacketAgeMs: 2000,      // pipeline.py:65
    maxJitterMs: 1000,         // pipeline.py:66
    trimMs: 10,                // pipeline.py:68
    silenceRms: 200,           // pipeline.py:69
    MAX_CONCEAL_GAP: 8,        // pipeline.py:70
    TRIM_HYSTERESIS: 2,        // pipeline.py:71
  };

  /* ===================================================================== *
   * JitterBuffer — jitter_buffer.py
   * ===================================================================== */
  class JitterBuffer {
    constructor(capacity = 8) {
      this.capacity = capacity;
      this.items = new Map();     // seq -> [rate, format, payload, sentMs]
      this.lowest = null;
      this.lastServed = null;
      this.dropped = 0;
      this.duplicates = 0;
      this.missing = 0;
      this.receivedUnique = 0;
      this.lastSeq = null;
    }

    get size() { return this.items.size; }

    // jitter_buffer.py:37-44
    get lossBp() {
      const total = this.missing + this.receivedUnique;
      return total <= 0 ? 0 : Math.round((this.missing / total) * 10000);
    }

    snapshot() { return Array.from(this.items.values()); }

    // jitter_buffer.py:62-87
    add(seq, payload) {
      if (this.lastServed !== null && seq <= this.lastServed) { this.dropped++; return 'late'; }
      if (this.items.has(seq)) { this.duplicates++; return 'duplicate'; }
      if (this.lastSeq !== null) {
        const gap = (seq - this.lastSeq) >>> 0;
        if (gap > 0 && gap < 0x80000000) {
          this.missing += gap - 1;          // hueco hacia delante
          this.lastSeq = seq;
        }
        // hueco hacia atrás: no toca la base (línea 79)
      } else {
        this.lastSeq = seq;
      }
      this.receivedUnique++;
      this.items.set(seq, payload);
      if (this.lowest === null || seq < this.lowest) this.lowest = seq;
      while (this.items.size > this.capacity) this._evictLowest();
      return 'ok';
    }

    // jitter_buffer.py:93-102
    popWithSeq() {
      if (this.items.size === 0) return null;
      const seq = this.lowest;
      const item = this.items.get(seq);
      this.items.delete(seq);
      this.lastServed = seq;
      this.lowest = this.items.size ? Math.min(...this.items.keys()) : null;
      return [seq, item];
    }

    evictOldest() { this._evictLowest(); }

    // jitter_buffer.py:122-128
    _evictLowest() {
      if (this.lowest === null) return;
      this.items.delete(this.lowest);
      this.dropped++;
      this.lowest = this.items.size ? Math.min(...this.items.keys()) : null;
    }

    clear() {
      this.items.clear();
      this.lowest = null;
      this.lastServed = null;
      this.missing = 0;
      this.receivedUnique = 0;
      this.lastSeq = null;
      this.dropped = 0;
      this.duplicates = 0;
    }
  }

  /* ===================================================================== *
   * PacketPipeline — pipeline.py
   * ===================================================================== */
  class PacketPipeline {
    constructor(opts = {}) {
      const c = Object.assign({}, DEFAULTS, opts);
      this.key = opts.key;
      this.c = c;
      this.outputRate = opts.outputRate || 44100;
      this.jitter = new JitterBuffer(c.capacity);

      this.maxOutputBuffer = Math.max(4, (this.outputRate * c.OUTPUT_BUFFER_MAX_MS / 1000) | 0);
      this.trimN = Math.max(1, ((this.outputRate * Math.max(1, c.trimMs)) / 1000) | 0);
      this.cfN = Math.max(1, ((this.outputRate * 5) / 1000) | 0);
      this.silenceRms = Math.max(1, c.silenceRms);

      this.started = false;
      this.startedAt = 0;
      this.lastPlayedSent = 0;
      this.newestSent = 0;
      this.expectedSeq = null;
      this.resampler = null;
      this.resamplerSpeed = null;
      this.outBuf = new Int16Array(0);
      this.speedPpm = 0;
      this.lastPacketT = -Infinity;
      this.recvTimes = [];
      this.tuneT = 0;
      this.tuneUnderruns = 0;
      this.ewmaSize = null;
      this.recvEwma = null;
      this.packetMs = 20.0;
      this.recvPpm = 0;
      this.pPpm = 0;
      this.iGain = Math.max(1, (c.tuneStepPpm / 5) | 0);
      this.fill = c.initialFill;
      this.lastUnderrunT = -Infinity;
      this.plc = new DSP.WaveformPLC(this.outputRate);

      this.latMin = null;
      this.latSum = 0;
      this.latCount = 0;
      this.latMax = 0;
      this.latLast = 0;

      // interruptores de la simulación (no existen en el código real)
      this.enablePlc = true;
      this.enableDrift = true;
      this.enableTrim = true;
      // decodificador Opus inyectado (en el PC real es opus_codec.OpusDecoder)
      this.decoder = opts.decoder || null;
      // seq recientemente servidos (para la vista del jitter buffer)
      this.recentServed = [];
      // seq -> muestras ocultadas por el PLC al recuperar ese hueco
      this.concealBySeq = new Map();

      // telemetría para la interfaz
      this.trace = [];
      // ensamblado: cada paquete que sale del jitter buffer se decodifica y se
      // concatena al flujo de salida (`outBuf`), del que el callback de audio
      // va arrancando bloques de 5 ms.
      this.concatPackets = 0;
      this.concatSamples = 0;
      this.concatMs = 0;
      this.concatLog = [];          // últimos empalmes: {seq, samples, hole}
      this.stats = {
        received: 0, auth_errors: 0, protocol_errors: 0, dropped: 0,
        duplicates: 0, underruns: 0, underruns_idle: 0,
        concealed_frames: 0, concealed_ms: 0, latency_resets: 0,
        splices: 0, dup_silences: 0, resyncs: 0,
      };
    }

    isActive(now) { return now - this.lastPacketT <= this.c.activeTimeout * 1000; }

    /**
     * feed(): procesa un datagrama. `now` es el reloj del receptor en ms.
     * Devuelve 'accepted' | 'auth' | 'protocol'.
     */
    feed(bytes, now, wallClockMs) {
      this.stats.received++;
      let pkt;
      try {
        pkt = P.parsePacketV2(this.key, bytes);
      } catch (e) {
        if (/tag/i.test(e.message)) { this.stats.auth_errors++; return 'auth'; }
        this.stats.protocol_errors++;
        return 'protocol';
      }
      this._trackLatency(pkt, wallClockMs);
      const sent = pkt.sentMs | 0;
      if (sent > this.newestSent) this.newestSent = sent;
      const verdict = this.jitter.add(pkt.seq, [pkt.sampleRate, pkt.format, pkt.payload, sent]);

      this.recvTimes.push(now);
      const cutoff = now - 2.0 * 1000;
      while (this.recvTimes.length && this.recvTimes[0] < cutoff) this.recvTimes.shift();

      // pipeline.py:186-190 — tope por TIEMPO del jitter buffer
      while (this.jitterAudioMs() > this.c.maxJitterMs) {
        this.jitter.evictOldest();
        this.stats.dropped++;
      }
      this.lastPacketT = now;
      if (!this.started && this.jitter.size >= this.fill) {
        this.started = true;
        this.startedAt = now;
      }
      this._maybeTune(now);
      return verdict;
    }

    _trackLatency(pkt, wallClockMs) {
      const sentMs = pkt.sentMs | 0;
      if (sentMs <= 0) return;
      let lat = Math.round(wallClockMs) - sentMs;
      if (lat < 0) lat = 0;
      this.latLast = lat;
      this.latCount++;
      this.latSum += lat;
      if (this.latMin === null || lat < this.latMin) this.latMin = lat;
      if (lat > this.latMax) this.latMax = lat;
    }

    /* ---------------- salida ---------------- */

    /** Devuelve exactamente n muestras int16 listas para el dispositivo. */
    pull(n, now) {
      this._drainOutputBuffer();
      while (this.outBuf.length < n) {
        if (!this.started) { this._pad(n); break; }
        const popped = this.jitter.popWithSeq();
        if (popped === null) {
          // pipeline.py:223-233 — hueco del búfer: ocultar, no cortar
          if (this.isActive(now)) {
            this.stats.underruns++;
            this.lastUnderrunT = now;
            this._growFill();
          } else {
            this.stats.underruns_idle++;
          }
          this.expectedSeq = null;
          this._recordConceal(this.jitter.lastServed === null ? 0 : (this.jitter.lastServed + 1) >>> 0, n);
          this._appendConceal(n - this.outBuf.length, 'underrun');
          break;
        }
        const seq = popped[0];
        const item = popped[1];
        this.recentServed.push(seq);
        if (this.recentServed.length > 400) this.recentServed.shift();
        const [sampleRate, fmt, payload, sentMs] = item;
        this.packetMs = fmt === FORMAT_OPUS ? 20.0 : (payload.length / (2.0 * Math.max(1, sampleRate))) * 1000.0;

        // pipeline.py:243-248 — hueco de secuencia
        if (this.expectedSeq !== null && seq !== this.expectedSeq) {
          const gap = (seq - this.expectedSeq) >>> 0;
          if (gap > 0 && gap <= this.c.MAX_CONCEAL_GAP) {
            this._concealGap(gap, sampleRate, fmt, payload, seq);
          } else if (gap > this.c.MAX_CONCEAL_GAP) {
            this.stats.resyncs++;
          }
        }
        this.expectedSeq = (seq + 1) >>> 0;

        // pipeline.py:250-256 — antigüedad relativa al paquete más nuevo
        if (this.c.maxPacketAgeMs && sentMs && this.newestSent &&
            sentMs < this.newestSent - this.c.maxPacketAgeMs) {
          this.stats.dropped++;
          continue;
        }
        if (sentMs) this.lastPlayedSent = sentMs;

        let x, inRate;
        if (fmt === FORMAT_OPUS) {
          x = this._decodeOpus(payload, seq);
          if (x.length === 0) continue;
          inRate = 48000;                     // pipeline.py:263
        } else {
          x = bytesToInt16(payload);          // np.frombuffer(payload, dtype=np.int16)
          inRate = sampleRate;
        }

        if (this.resampler === null || this.resampler.inputRate !== inRate) {
          if (this.resampler !== null) this.resampler = null;
          this.resampler = new DSP.Resampler(inRate, this.outputRate, this.speedPpm);
          this.resamplerSpeed = this.speedPpm;
        } else if (this.resamplerSpeed !== this.speedPpm) {
          // pipeline.py:276-280 — pasos de ±50 ppm para no saltar de fase
          const cur = this.resamplerSpeed === null ? 0 : this.resamplerSpeed;
          const delta = this.speedPpm - cur;
          const step = delta > 50 ? 50 : (delta < -50 ? -50 : delta);
          this.resamplerSpeed = cur + step;
          this.resampler.setSpeed(this.resamplerSpeed);
        }
        let y = this.resampler.process(x, x.length);
        if (y.length === 0) continue;

        if (this.enablePlc) {
          if (this.plc.active) this.plc.resume(y, this.outputRate);
          else this.plc.observe(y, this.outputRate);
        }
        if (this.enableTrim) {
          const before = y.length;
          y = this._maybeTrim(y);
          if (y.length < before) this.stats.splices++;
          else if (y.length > before) this.stats.dup_silences++;
        }
        this._concatAppend(seq, y.length);
        this.outBuf = this.outBuf.length === 0 ? y : concat(this.outBuf, y);
      }
      const out = this.outBuf.subarray(0, n);
      this.outBuf = this.outBuf.slice(n);
      return out instanceof Int16Array ? out : Int16Array.from(out);
    }

    _pad(n) {
      const missing = n - this.outBuf.length;
      if (missing > 0) this.outBuf = concat(this.outBuf, new Int16Array(missing));
    }

    /** Un paquete decodificado se pegado al final del flujo en ensamblado. */
    _concatAppend(seq, samples) {
      if (samples <= 0) return;
      this.concatPackets++;
      this.concatSamples += samples;
      this.concatMs += (samples / this.outputRate) * 1000;
      this._concatLog(seq >>> 0, samples, false);
    }

    _concatLog(seq, samples, hole, reason) {
      this.concatLog.push({ seq, samples, hole, reason });
      if (this.concatLog.length > 64) this.concatLog.shift();
    }

    _appendConceal(n, reason) {
      n = n | 0;
      if (n <= 0) return;
      let chunk;
      if (!this.enablePlc) {
        chunk = new Int16Array(n);
      } else {
        chunk = this.plc.conceal(n);
      }
      this.outBuf = concat(this.outBuf, chunk);
      this.stats.concealed_frames++;
      this.stats.concealed_ms += Math.round((n / Math.max(1, this.outputRate)) * 1000);
      this.trace.push({ type: 'conceal', samples: n, reason, ms: Math.round((n / this.outputRate) * 1000) });
      // el hueco también forma parte del ensamblado: queda una marca en el flujo
      this._concatLog(null, n, true, reason);
    }

    _concealGap(gap, sampleRate, fmt, payload, seq) {
      const perMs = fmt === FORMAT_OPUS ? 20.0 : (payload.length / (2.0 * Math.max(1, sampleRate))) * 1000.0;
      const missingMs = Math.min(perMs * gap, this.plc.maxConcealMs);
      const n = Math.round((missingMs / 1000) * this.outputRate);
      this._appendConceal(n, 'gap' + gap);
      this._recordConceal(seq >>> 0, n);
    }

    /** Asocia las muestras ocultadas al seq donde ocurrió, para la vista. */
    _recordConceal(seq, samples) {
      this.concealBySeq.set(seq >>> 0, samples);
      if (this.concealBySeq.size > 2000) {
        const first = this.concealBySeq.keys().next().value;
        this.concealBySeq.delete(first);
      }
    }

    /* --------- corrección de deriva por empalme de silencios --------- */
    _maybeTrim(y) {
      if (!this.started || y.length === 0) return y;
      const size = this.jitter.size;
      if (size > this.fill + this.c.TRIM_HYSTERESIS) {
        const t = DSP.spliceSilence(y, this.trimN, this.silenceRms, this.cfN);
        if (t.length < y.length) return t;
      } else if (size < this.fill - this.c.TRIM_HYSTERESIS) {
        const t = DSP.duplicateSilence(y, this.trimN, this.silenceRms, this.cfN);
        if (t.length > y.length) return t;
      }
      return y;
    }

    _drainOutputBuffer() {
      let guard = 0;
      while (this.outBuf.length > this.maxOutputBuffer && guard < 64) {
        const t = DSP.spliceSilence(this.outBuf, this.trimN, this.silenceRms, this.cfN);
        if (t.length >= this.outBuf.length) break;
        this.outBuf = t;
        guard++;
      }
      if (this.outBuf.length > this.maxOutputBuffer) {
        this.stats.latency_resets++;
        this.outBuf = this.outBuf.slice(this.outBuf.length - this.maxOutputBuffer);
      }
    }

    /* --------- opus --------- */
    _decodeOpus(payload, seq) {              // pipeline.py:353-361
      if (typeof this.decoder !== 'function') return new Int16Array(0);
      try {
        return this.decoder(payload, seq);
      } catch (e) {
        return new Int16Array(0);            // error de decodificación → salto
      }
    }

    /* --------- colchón adaptativo --------- */
    _growFill() {
      if (this.c.maxFill > this.c.initialFill) this.fill = Math.min(this.c.maxFill, this.fill + 1);
    }

    /* --------- controlador de velocidad (deriva de reloj) --------- */
    _maybeTune(now) {
      if (now - this.tuneT < this.c.tuneIntervalS * 1000) return;
      if (!this.started || now - this.startedAt < 3 * this.c.tuneIntervalS * 1000) return;
      this.tuneT = now;

      if (this.fill > this.c.initialFill && (now - this.lastUnderrunT) / 1000 > this.c.stableTime) {
        this.fill -= 1;
      }

      // (1) feedforward MUY filtrado — diagnóstico, NO entra al control
      const rate = this.recvRate();
      if (rate > 0) {
        this.recvEwma = this.recvEwma === null ? rate
          : (1 - this.c.DRIFT_FF_ALPHA) * this.recvEwma + this.c.DRIFT_FF_ALPHA * rate;
      }
      let ff = 0;
      if (this.recvEwma && this.packetMs > 0) {
        const nominal = 1000.0 / this.packetMs;
        if (nominal > 0) ff = ((nominal - this.recvEwma) / nominal) * 1e6;
      }
      this.recvPpm = Math.round(ff);

      // (2) error de nivel con zona muerta + integrador
      const size = this.jitter.size;
      this.ewmaSize = this.ewmaSize === null ? size
        : (1 - this.c.LEVEL_ALPHA) * this.ewmaSize + this.c.LEVEL_ALPHA * size;
      let error = this.fill - this.ewmaSize;
      const underruns = this.stats.underruns;
      if (underruns > this.tuneUnderruns) {
        this.tuneUnderruns = underruns;
        error = Math.max(error, 1.0) + 2.0;
      }
      let e;
      if (error > this.c.DRIFT_DEAD_ZONE) e = error - this.c.DRIFT_DEAD_ZONE;
      else if (error < -this.c.DRIFT_DEAD_ZONE) e = error + this.c.DRIFT_DEAD_ZONE;
      else e = 0.0;

      const pTerm = this.c.tuneStepPpm * e;
      if (e !== 0) this.pPpm += this.iGain * e;
      else this.pPpm *= 0.95;
      this.pPpm = Math.max(-this.c.MAX_SPEED_PPM, Math.min(this.c.MAX_SPEED_PPM, this.pPpm));

      // (3) combinar, recortar y limitar la tasa de cambio
      let raw = this.enableDrift ? pTerm + this.pPpm : 0;
      raw = Math.max(-this.c.MAX_SPEED_PPM, Math.min(this.c.MAX_SPEED_PPM, raw));
      let delta = raw - this.speedPpm;
      if (delta > this.c.MAX_TUNE_DELTA_PPM) delta = this.c.MAX_TUNE_DELTA_PPM;
      else if (delta < -this.c.MAX_TUNE_DELTA_PPM) delta = -this.c.MAX_TUNE_DELTA_PPM;
      const prev = this.speedPpm;
      this.speedPpm = Math.round(this.speedPpm + delta);
      this.lastTune = {
        t: now, error, e, pTerm, pPpm: this.pPpm, speed: this.speedPpm,
        prev, ewmaSize: this.ewmaSize, fill: this.fill, recvRate: rate, recvPpm: this.recvPpm,
      };
    }

    jitterAudioMs() {
      let total = 0;
      for (const it of this.jitter.snapshot()) {
        const [rate, fmt, payload] = it;
        total += fmt === FORMAT_OPUS ? 20.0 : (payload.length / (2.0 * Math.max(1, rate))) * 1000.0;
      }
      return total;
    }

    bufferLatencyMs() {
      return Math.round(this.jitterAudioMs() + (this.outBuf.length / Math.max(1, this.outputRate)) * 1000);
    }

    recvRate() {
      const n = this.recvTimes.length;
      if (n < 2) return 0;
      const w = (this.recvTimes[n - 1] - this.recvTimes[0]) / 1000;
      if (w <= 0) return 0;
      return (n - 1) / w;
    }

    getStats() {
      const s = Object.assign({}, this.stats);
      s.jitter_dropped = this.jitter.dropped;   // ya servidos / expulsados por capacidad
      s.buffer = this.jitter.size;
      s.buffer_items = Array.from(this.jitter.items.keys());
      s.recent_served = this.recentServed;
      s.conceal_seq = Array.from(this.concealBySeq);
      s.lowestSeq = this.jitter.lowest;
      s.lastServed = this.jitter.lastServed;
      s.active = this.isActive(this._now || 0);
      s.speed_ppm = this.speedPpm;
      s.recv_ppm = this.recvPpm;
      s.jitter_fill = this.fill;
      s.loss_bp = this.jitter.lossBp;
      s.latency_min = this.latMin === null ? 0 : this.latMin;
      s.latency_avg = this.latCount ? Math.round(this.latSum / this.latCount) : 0;
      s.latency_max = this.latMax;
      s.latency_last = this.latLast;
      s.latency_buffer_ms = this.bufferLatencyMs();
      s.latency_cola_ms = Math.round(Math.max(0, this.newestSent - this.lastPlayedSent));
      s.output_rate_hint = this.outputRate;
      s.recv_rate = this.recvRate();
      s.jitter_audio_ms = this.jitterAudioMs();
      s.out_buf_ms = Math.round((this.outBuf.length / this.outputRate) * 1000);
      s.plc_active = this.plc.active;
      s.missing = this.jitter.missing;
      s.received_unique = this.jitter.receivedUnique;
      s.concat_packets = this.concatPackets;
      s.concat_samples = this.concatSamples;
      s.concat_ms = Math.round(this.concatMs);
      s.concat_pending_ms = Math.round((this.outBuf.length / this.outputRate) * 1000);
      s.concat_log = this.concatLog;
      return s;
    }
  }

  function concat(a, b) {
    if (a.length === 0) return b;
    if (b.length === 0) return a;
    const r = new Int16Array(a.length + b.length);
    r.set(a, 0);
    r.set(b, a.length);
    return r;
  }

  /** PCM16 nativo little-endian → Int16Array (equivalente a np.frombuffer). */
  function bytesToInt16(u8) {
    const n = u8.length >> 1;
    const out = new Int16Array(n);
    const dv = new DataView(u8.buffer, u8.byteOffset, u8.length);
    for (let i = 0; i < n; i++) out[i] = dv.getInt16(i * 2, true);
    return out;
  }

  /* ===================================================================== *
   * Opus "modelado": tamaño real de frame + reconstruction del decoder
   * ===================================================================== *
   * El codificador real es MediaCodec (Opus, 128 kbit/s, frames de 20 ms).
   * Aquí se calcula el tamaño comprimido con el mismo presupuesto de bits
   * (128 kbit/s → 320 B por frame de 20 ms) modulándolo por el contenido real
   * de la señal: Opus gasta más bits en ruido/música que en voz o silencio.
   * El PCM del frame viaja aparte y hace de salida del decodificador, pasando
   * por un limitador de banda de 15 kHz (ancho de banda típico de Opus a
   * 128 kbit/s en fullband).
   */
  class ModeledOpus {
    constructor(rate = 48000, bitRate = 128000, frameMs = 20) {
      this.rate = rate;
      this.bitRate = bitRate;
      this.frameMs = frameMs;
      this.bandLimitHz = 15000;
      this.a = Math.exp(-2 * Math.PI * this.bandLimitHz / rate);
      this.z1 = 0; this.z2 = 0;
    }

    /** Bytes que ocuparía este frame: parte de la tasa nominal. */
    frameBytes(pcm) {
      const nominal = (this.bitRate * this.frameMs) / 8000; // 320 B a 128 kbit/s
      let e = 0, peak = 0;
      for (let i = 0; i < pcm.length; i++) {
        const v = pcm[i] / 32768;
        e += v * v;
        if (Math.abs(v) > peak) peak = Math.abs(v);
      }
      const rms = Math.sqrt(e / Math.max(1, pcm.length));
      const crest = peak / Math.max(1e-4, rms);   // 1 = senoidal puro, alto = ruido
      // 0,55x en silencio · ~1,0x en voz · ~1,9x en ruido/música
      const content = 0.55 + 1.35 * Math.min(1, crest / 6);
      const factor = 0.55 + 0.45 * Math.min(1, rms * 3.2) * (0.6 + 0.4 * content);
      const noise = 0.92 + Math.random() * 0.16;
      return Math.max(12, Math.round(nominal * factor * noise));
    }

    /** Salida del decodificador: limitador de banda + cuantización suave. */
    decode(pcm) {
      const out = new Int16Array(pcm.length);
      const a = this.a;
      let z1 = this.z1, z2 = this.z2;
      for (let i = 0; i < pcm.length; i++) {
        const x = pcm[i] / 32768;
        const y = (1 - a) * x + a * z1;         // paso bajo de 1 polo
        const y2 = (1 - a) * y + a * z2;        // 2º polo → −12 dB/oct
        z1 = y; z2 = y2;
        let v = y2;
        // dither suave a 14 bits (efecto del redondeo interno del codec)
        v += (Math.random() - 0.5) * 2 / 16384;
        out[i] = Math.max(-32768, Math.min(32767, Math.round(v * 32768)));
      }
      this.z1 = z1; this.z2 = z2;
      return out;
    }
  }

  MS.Receiver = { PacketPipeline, JitterBuffer, ModeledOpus, DEFAULTS };
})(typeof window !== 'undefined' ? window : globalThis);