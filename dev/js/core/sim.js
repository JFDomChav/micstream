/* =========================================================================
 * MicStream · dev/core/sim.js
 * -------------------------------------------------------------------------
 * Orquestador: mueve los dos relojes (el del teléfono y el del PC), ejecuta
 * los tres hilos reales de cada lado y entrega los paquetes al receptor.
 *
 *   Teléfono (Android)                  PC (Python)
 *   ────────────────                    ──────────
 *   AudioCapturer  (THREAD_PRIORITY_URGENT_AUDIO)
 *   OpusEncoder / PacketBuilder
 *   UdpSender.send (audioSocket) ──────► recvfrom(4096) [mic_listener]
 *                                        PacketPipeline.feed
 *   UdpFeedback    (fbSocket) ◄────────── _send_feedback cada 1,0 s
 *   sounddevice OutputStream ◄── pull(n)  bloques de 5 ms
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const P = MS.Protocol;
  const DSP = MS.DSP;

  const FEEDBACK_INTERVAL = 1.0;        // mic_listener.py:26 (segundos)
  const RECV_TIMEOUT = 0.2;             // mic_listener.py:56
  const WAVE_LEN = 8192;               // ventana de forma de onda (~170 ms)

  class Simulation {
    constructor(opts = {}) {
      this.password = opts.password || 'micstream';
      this.presetName = opts.preset || 'opus';
      this.outputRate = opts.outputRate || 48000;
      this.net = new MS.Network.Network();
      this.signal = new DSP.TestSignal(P.PRESETS[this.presetName].rate);
      this.signal.onChunk = () => {};

      this.events = [];              // registro para la interfaz
      this.enabled = false;
      this.packets = [];             // datagramas en vuelo (para el canvas)
      this.feedbackInFlight = [];
      this.feedbackLog = [];
      this.statsTimer = 0;
      this.opts = {
        plc: true, drift: true, trim: true, feedback: true,
        senderPpm: 0, captureStalls: 0, netEnabled: true,
      };
      this.reset();
    }

    /* --------------------------------------------------------------- ciclo */

    reset() {
      const key = MS.Crypto.deriveKey(this.password);
      this.key = key;
      const preset = P.PRESETS[this.presetName];
      this.preset = preset;

      this.simMs = 0;                    // reloj del PC (receptor), ms
      this.senderMs = 0;                 // elapsedRealtime del teléfono, ms
      this.epochOffsetMs = 1750000000000; // wall-clock ↔ elapsedRealtime
      this.wallClockMs = this.epochOffsetMs;

      this.net.reset();
      this.packets.length = 0;
      this.feedbackInFlight.length = 0;
      this.feedbackLog.length = 0;
      this.events.length = 0;
      this.pcmOfFrame = new Map();
      this.lastPayloadBytes = preset.format === P.FORMAT_OPUS
        ? (preset.bitRate * preset.frameMs) / 8000   // 320 B a 128 kbit/s
        : P.chunkBytes(preset);
      this.lostSeqs = new Set();
      this.dupeSeqs = new Set();
      this.deliveredSeqs = new Set();

      const self = this;
      this.engine = new MS.Sender.StreamingEngine(this.presetName, key, (packet, meta) => {
        meta.wireTime = self.simMs;
        self.lastPayloadBytes = meta.payloadBytes;
        // El decodificador Opus real solo ve los bytes cifrados; aquí se
        // guarda el PCM original del frame para que el modelo de decodificación
        // tenga material real que reconstruir.
        if (meta.frame) self.pcmOfFrame.set(frameKey(meta.session, meta.seq), meta.frame);
        const item = self.net.send(packet, meta, self.simMs);
        if (item) {
          self.net.push(item);
          self.packets.push({
            seq: item.seq, packetBytes: item.packetBytes, payloadBytes: item.payloadBytes,
            packet: item.packet,
            redundant: !!item.redundant, t0: self.simMs, t1: item.arrival,
            oneWay: item.oneWay, state: 'inFlight',
          });
        } else {
          this._noteLost(meta.seq, meta.redundant);
          self.packets.push({
            seq: meta.seq, packetBytes: meta.packetBytes, payloadBytes: meta.payloadBytes,
            redundant: !!meta.redundant, lost: true, t0: self.simMs,
            t1: self.simMs + self.net.oneWay(self.simMs),
            oneWay: 0, state: 'lost',
          });
        }
        if (self.packets.length > 500) self.packets.shift();
      });
      this.engine.fbPort = 40000 + Math.floor(Math.random() * 20000);
      this.engine.decoderModel = preset.format === P.FORMAT_OPUS
        ? new MS.Receiver.ModeledOpus(preset.rate, preset.bitRate, preset.frameMs)
        : null;

      this.opusDecoder = preset.format === P.FORMAT_OPUS
        ? new MS.Receiver.ModeledOpus(preset.rate, preset.bitRate, preset.frameMs)
        : null;

      this.pipeline = new MS.Receiver.PacketPipeline({
        key,
        outputRate: this.outputRate,
        initialFill: MS.Receiver.DEFAULTS.initialFill,
        maxFill: MS.Receiver.DEFAULTS.maxFill,
        decoder: (payload, seq) => {
          const pcm = self.pcmOfFrame.get(frameKey(self.engine.session, seq));
          if (!pcm) return new Int16Array(0);
          self.pcmOfFrame.delete(frameKey(self.engine.session, seq));
          return self.opusDecoder.decode(pcm);
        },
      });
      this.applyOpts();
      this.pipeline.enablePlc = this.opts.plc;
      this.pipeline.enableDrift = this.opts.drift;
      this.pipeline.enableTrim = this.opts.trim;

      this.outputRing = [];             // muestras que el "dispositivo" reproduce
      this.outputSamples = 0;
      this.waveform = new Int16Array(WAVE_LEN);
      this.concealMask = new Uint8Array(WAVE_LEN);
      this.waveformPos = 0;
      this.concealMarks = [];           // tramos ocultados (registro)

      this.nextFeedback = FEEDBACK_INTERVAL * 1000;
      this.lastFeedbackWall = 0;
      this.startedAt = 0;
      this.wallMsAtStart = this.wallClockMs;
    }

    setPreset(name) {
      this.presetName = name;
      this.signal = new DSP.TestSignal(P.PRESETS[name].rate);
      this.signal.onChunk = () => {};
      this.reset();
    }

    /** Propaga los interruptores al pipeline del receptor. */
    applyOpts() {
      if (!this.pipeline) return;
      this.pipeline.enablePlc = this.opts.plc;
      this.pipeline.enableDrift = this.opts.drift;
      this.pipeline.enableTrim = this.opts.trim;
      this.net.enabled = this.opts.netEnabled !== false;
    }

    log(kind, text, extra) {
      this.events.push({ t: this.simMs, wall: this.wallClockMs, kind, text, extra });
      if (this.events.length > 400) this.events.shift();
    }

    /* ---------------------------------------------------------- simulación */

    /**
     * Avanza la simulación `dtMs` de tiempo simulado.
     * El reloj avanza en pasos finos (captura + red) y el callback de audio
     * consume bloques de 5 ms según el TIEMPO de audio, igual que
     * `sd.OutputStream(blocksize = rate*5/1000)`.
     */
    step(dtMs) {
      if (!this.enabled) return;
      const preset = this.preset;
      const chunkSamples = P.chunkSamples(preset);
      const senderRate = 1 + this.opts.senderPpm / 1e6;
      const block = Math.max(1, (this.outputRate * 5 / 1000) | 0);

      let remaining = dtMs;
      let guard = 0;
      while (remaining > 1e-9 && guard++ < 4000) {
        const slice = Math.min(remaining, 2);
        this.simMs += slice;
        this.senderMs += slice * senderRate;
        this.wallClockMs += slice;
        this.net.tick(slice);
        this.engine.senderNowUs = this.senderMs * 1000;

        // ---- TELEFONO: AudioRecord → chunk → cifrado → send ----
        // El reloj de DENTRO del móvil (y por tanto su reloj de audio) es el
        // que lleva la deriva: captura `slice*senderRate` muestras por
        // `slice` de tiempo del PC. Esa diferencia es la que el controlador de
        // velocidad del receptor tiene que corregir.
        const captured = this._capture(slice * senderRate, chunkSamples);
        this.engine.capturer.supply(captured);
        this.engine.capturer.step(this.senderMs, this.epochOffsetMs);

        // ---- RED: entrega al socket del PC ----
        const arrived = this.net.deliver(this.simMs);
        for (let i = 0; i < arrived.length; i++) this._accept(arrived[i]);

        // ---- Feedback PC → teléfono cada 1,0 s (mic_listener._send_feedback) ----
        if (this.simMs >= this.nextFeedback) {
          this.nextFeedback = this.simMs + FEEDBACK_INTERVAL * 1000;
          this._sendFeedback();
        }
        for (let i = this.feedbackInFlight.length - 1; i >= 0; i--) {
          if (this.feedbackInFlight[i].arrival <= this.simMs) {
            const fb = P.parseFeedback(this.feedbackInFlight[i].bytes);
            if (fb) {
              this.engine.onFeedback(fb, this.senderMs * 1000);
              this.feedbackLog.push({
                t: this.simMs, lossBp: fb.lossBp, echoSeq: fb.echoSeq,
                duplicating: this.engine.duplicate,
              });
              if (this.feedbackLog.length > 600) this.feedbackLog.shift();
            }
            this.feedbackInFlight.splice(i, 1);
          }
        }
        remaining -= slice;
      }

      // ---- PC: el callback de audio pide un bloque de 5 ms ----
      this.audioAccMs = (this.audioAccMs || 0) + dtMs;
      let g2 = 0;
      while (this.audioAccMs >= 5 - 1e-9 && g2++ < 400) {
        this.audioAccMs -= 5;
        this._pullAudio(block);
      }
    }

    /** Genera las muestras que "entra" del micrófono en este tick. */
    _capture(dt, chunkSamples) {
      const preset = this.preset;
      // Acumulador fraccionario: si no, el redondeo de cada lectura
      // eliminaría justo la deriva de reloj que se quiere medir.
      this._frac = (this._frac || 0) + (preset.rate * dt) / 1000;
      const n = Math.floor(this._frac);
      this._frac -= n;
      if (n <= 0) return null;
      const buf = new Int16Array(n);
      this.signal.render(n, buf);

      // Retraso del hilo de captura: el sistema no programa el hilo durante un
      // intervalo (throttling en segundo plano, pantalla apagada). NO se
      // descarta nada: el audio se acumula y se envía luego de golpe.
      // AudioCapturer.kt:95-101 — solo se reancla la cadencia si el retraso
      // supera chunkMs*16 + 50 ms, porque antes el hardware aún tiene audio.
      const now = this.simMs;
      if (this._stallUntil && now < this._stallUntil) {
        this._stallBuffer = appendI16(this._stallBuffer || new Int16Array(0), buf);
        return null;
      }
      this._stallUntil = 0;
      if (this.opts.captureStalls > 0 &&
          Math.random() < (this.opts.captureStalls / 100) * (dt / 5)) {
        this._stallUntil = now + 40 + Math.random() * 360;    // 40 – 400 ms
        this._stallBuffer = appendI16(this._stallBuffer || new Int16Array(0), buf);
        return null;
      }
      if (this._stallBuffer && this._stallBuffer.length) {
        const all = this._stallBuffer;
        this._stallBuffer = null;
        this.engine.capturer.bursts++;
        return all;
      }
      return buf;
    }

    _noteLost(seq, redundant) {
      // Un envío redundante perdido no cuenta como pérdida real: su seq ya
      // está en el juego por el envío principal.
      if (redundant) return;
      this.lostSeqs.add(seq >>> 0);
      if (this.lostSeqs.size > 3000) {
        const drop = Array.from(this.lostSeqs).slice(0, 1000);
        for (const s of drop) this.lostSeqs.delete(s);
      }
    }

    _accept(item) {
      const verdict = this.pipeline.feed(item.packet, this.simMs, this.wallClockMs);
      item.receivedAt = this.simMs;
      item.verdict = verdict;
      if (verdict === 'ok') {
        // seq realmente entregados al jitter buffer (visión del receptor)
        this.deliveredSeqs.add(item.seq >>> 0);
        if (this.deliveredSeqs.size > 4000) {
          const drop = Array.from(this.deliveredSeqs).slice(0, 1500);
          for (const s of drop) this.deliveredSeqs.delete(s);
        }
      }
      const tracked = this.packets.find(
        (p) => p.seq === item.seq && p.state === 'inFlight' && p.receivedAt === undefined
      );
      if (tracked) {
        tracked.state = 'delivered';
        tracked.receivedAt = this.simMs;
        tracked.verdict = verdict;
      }
      if (verdict === 'auth') {
        this.log('error', 'Paquete rechazado: fallo de autenticación AES-GCM', { seq: item.seq });
      } else if (verdict === 'duplicate') {
        this.dupeSeqs.add(item.seq >>> 0);
        if (this.dupeSeqs.size > 2000) {
          const drop = Array.from(this.dupeSeqs).slice(0, 800);
          for (const s of drop) this.dupeSeqs.delete(s);
        }
        this.log('dup', `Duplicado seq ${item.seq} descartado por el jitter buffer`, { seq: item.seq });
      } else if (verdict === 'late') {
        this.log('warn', `Paquete tardío seq ${item.seq} (ya servido)`, { seq: item.seq });
      }
    }

    _sendFeedback() {
      if (!this.opts.feedback) return;
      const st = this.pipeline.getStats();
      const bytes = P.buildFeedback(st.loss_bp, this.pipeline.jitter.lastSeq || 0);
      const fb = this.net.sendFeedback(bytes, this.simMs);
      this.lastFeedbackWall = this.wallClockMs;
      if (fb) this.feedbackInFlight.push(fb);
    }

    /** Callback de audio: pide `block` muestras y "suena" el resultado. */
    _pullAudio(block) {
      const out = this.pipeline.pull(block, this.simMs);
      this.pipeline._now = this.simMs;
      let conc = 0;
      if (this.pipeline.trace.length) {
        for (const c of this.pipeline.trace) {
          conc += c.samples;
          this.concealMarks.push({ start: this.outputSamples, samples: c.samples, reason: c.reason });
          this.log('conceal', `PLC: ${c.ms} ms ocultados (${c.reason})`, { samples: c.samples });
        }
        this.pipeline.trace.length = 0;
      }
      this.outputSamples += out.length;
      this._writeWaveform(out, Math.min(out.length, conc));
      if (this.concealMarks.length > 400) this.concealMarks.splice(0, 200);
    }

    /** Escribe el bloque en el anillo de forma de onda y su máscara de PLC. */
    _writeWaveform(chunk, concealSamples) {
      const w = this.waveform;
      const cm = this.concealMask;
      let off = 0;
      while (off < chunk.length) {
        const n = Math.min(chunk.length - off, w.length - this.waveformPos);
        w.set(chunk.subarray(off, off + n), this.waveformPos);
        cm.fill(0, this.waveformPos, this.waveformPos + n);
        if (off < concealSamples) {
          const m = Math.min(n, concealSamples - off);
          cm.fill(1, this.waveformPos, this.waveformPos + m);
        }
        this.waveformPos += n;
        off += n;
        if (this.waveformPos >= w.length) {
          this.waveform = w.slice();
          this.concealMask = cm.slice();
          this.waveformPos = 0;
          this.outputRing.push(this.waveform);
          if (this.outputRing.length > 8) this.outputRing.shift();
        }
      }
    }

    /* -------------------------------------------------------------- estado */

    getStats() {
      const pc = this.pipeline.getStats();
      const snd = this.engine.stats.snapshot();
      snd.sends_redund = this.engine.redundantSends;
      snd.redundant_pct = this.engine.packetsSent
        ? (this.engine.redundantSends / this.engine.packetsSent) * 100 : 0;
      const elapsed = Math.max(1, this.simMs);
      const preset = this.preset;
      const payloadNow = this.lastPayloadBytes || P.chunkBytes(preset);
      const pktNow = P.packetSize(this.presetName, payloadNow);

      return {
        pc, snd,
        simMs: this.simMs,
        elapsed,
        preset: this.presetName,
        lostSeqs: this.lostSeqs,
        dupeSeqs: this.dupeSeqs,
        deliveredSeqs: this.deliveredSeqs,
        pps: this.engine.packetsSent / (elapsed / 1000),
        ppsNominal: 1000 / (preset.format === P.FORMAT_OPUS ? preset.frameMs : preset.chunkMs),
        kbps: (this.engine.bytesSent * 8) / (elapsed / 1000) / 1000,
        payloadBytes: payloadNow,
        packetBytes: pktNow,
        net: {
          sent: this.net.sent, lost: this.net.lost,
          lossPct: this.net.sent ? (this.net.lost / this.net.sent) * 100 : 0,
          mean: this.net.meanDelay(), p95: this.net.p95Delay(),
          inFlight: this.net.inFlight,
        },
        sender: {
          chunks: this.engine.chunksEmitted,
          packets: this.engine.packetsSent,
          redundant: this.engine.redundantSends,
          reads: this.engine.capturer.reads,
          fragments: this.engine.capturer.fragments,
          bursts: this.engine.capturer.bursts,
          resyncs: this.engine.capturer.resyncs,
          bufferBytes: this.engine.capturer.bufferBytes,
          maxLagMs: this.engine.capturer.maxLagMs,
          backlogFrames: this.engine.encoder ? this.engine.encoder.backlog.length : 0,
          duplicating: this.engine.duplicate,
          session: this.engine.session,
          fbPort: this.engine.fbPort,
          triple: this.engine.triple.snapshot(this.engine.nowMs()),
        },
        outputSamples: this.outputSamples,
      };
    }
  }

  MS.Simulation = Simulation;
  MS.SIM_CONST = { FEEDBACK_INTERVAL, RECV_TIMEOUT };
  // session*2^32 excede 2^53: hay que usar una clave textual.
  function frameKey(session, seq) { return (session >>> 0) + ':' + (seq >>> 0); }
  function appendI16(a, b) {
    if (!a.length) return b;
    const r = new Int16Array(a.length + b.length);
    r.set(a, 0); r.set(b, a.length);
    return r;
  }
})(typeof window !== 'undefined' ? window : globalThis);