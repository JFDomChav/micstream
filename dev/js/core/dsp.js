/* =========================================================================
 * MicStream · dev/core/dsp.js
 * -------------------------------------------------------------------------
 * Puertos de las piezas de audio del receptor:
 *   - Resampler polyfase  ← PC/native/micstream_native.c (48 taps, ventana
 *     centrada para que la fase 0 sea identidad exacta, speed en ppm).
 *   - WaveformPLC          ← PC/plc.py (autocorrelación de tono, OLA, fade).
 *   - splice/duplicate_silence ← PC/plc.py (corrección de deriva por empalme).
 * Más un generador de señal de prueba y una FFT para el espectrograma.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});

  const PPM_DEN = 1000000;

  function gcd(a, b) { while (b) { const t = a % b; a = b; b = t; } return a; }

  /* ===================================================================== *
   * Remuestreador polyfase — micstream_native.c:86-253
   * ===================================================================== */
  class Resampler {
    constructor(inputRate, outputRate, speedPpm = 0) {
      this.inputRate = inputRate;
      this.outputRate = outputRate;
      const g = gcd(inputRate, outputRate);
      this.up = Math.round(outputRate / g);
      this.down = Math.round(inputRate / g);
      this.h = 24;              // 24 taps por lado -> 48 en total
      this.ntaps = 48;
      this.setSpeed(speedPpm);
      this.buf = new Float32Array(1 << 15);
      this.bufLen = 0;
      this.bufBase = 0;
      this.seenTotal = 0;
      this.producedTotal = 0;
      this.coef = this._buildCoef();
      this._grow(8192);
    }

    _buildCoef() {
      const { up, down, ntaps, h } = this;
      const c = new Float64Array(up * ntaps);
      const cutoff = up < down ? up / down : 1.0;
      for (let p = 0; p < up; p++) {
        const frac = p / up;
        for (let t = 0; t < ntaps; t++) {
          const k = t - h + 1;              // k en [-h+1, h]
          const off = k + frac;
          const x = Math.PI * cutoff * off;
          const kernel = Math.abs(off) < 1e-9 ? cutoff : cutoff * Math.sin(x) / x;
          const win = 0.5 * (1.0 + Math.cos((Math.PI * k) / h));
          c[p * ntaps + t] = kernel * win;
        }
      }
      return c;
    }

    setSpeed(ppm) {
      this.speedPpm = ppm;
      this.num = PPM_DEN + ppm;
      this.den = PPM_DEN;
    }

    _grow(need) {
      if (need <= this.buf.length) return;
      const n = new Float32Array(Math.max(need, this.buf.length * 2));
      n.set(this.buf.subarray(0, this.bufLen), 0);
      this.buf = n;
    }

    /** Mismo criterio de salida que `need` en micstream_native.c:176-178. */
    expectedOutput(inLen) {
      const target = Math.floor(((this.seenTotal + inLen) * this.up * this.num) / (this.down * this.den));
      return target - this.producedTotal;
    }

    /** Escribe muestras y devuelve todas las salidas pendientes. */
    process(input, inLen) {
      inLen = inLen === undefined ? input.length : inLen;
      if (inLen > 0) {
        this._grow(this.bufLen + inLen + this.ntaps + 16);
        for (let i = 0; i < inLen; i++) this.buf[this.bufLen + i] = input[i] / 32768.0;
        this.bufLen += inLen;
        this.seenTotal += inLen;
      }
      const need = this.expectedOutput(0);
      if (need <= 0) return new Int16Array(0);

      const { up, down, num, den, ntaps, h, coef, buf } = this;
      const out = new Int16Array(need);
      const Q = up * num;
      const avail = this.bufBase + this.bufLen;
      for (let o = 0; o < need; o++) {
        const m = this.producedTotal + o;
        const P = m * down * den;
        const i = Math.floor(P / Q);
        let phase = Math.floor(((P - i * Q) * up) / Q);
        if (phase >= up) phase = up - 1;
        if (phase < 0) phase = 0;
        let acc = 0.0;
        const cOff = phase * ntaps;
        for (let t = 0; t < ntaps; t++) {
          const j = i - t + h - 1;
          if (j >= this.bufBase && j < avail) acc += coef[cOff + t] * buf[j - this.bufBase];
        }
        let s = acc * 32768.0;
        if (s > 32767.0) s = 32767.0;
        else if (s < -32768.0) s = -32768.0;
        out[o] = s < 0 ? (s - 0.5) | 0 : (s + 0.5) | 0;
      }

      const mLast = this.producedTotal + need - 1;
      const iLast = Math.floor((mLast * down * den) / Q);
      let historyStart = iLast + 1 - h;
      if (historyStart < 0) historyStart = 0;
      const drop = historyStart - this.bufBase;
      if (drop > 0) {
        const keep = this.bufLen - drop;
        if (keep > 0) this.buf.copyWithin(0, drop, this.bufLen);
        this.bufLen = Math.max(0, keep);
        this.bufBase = historyStart;
      }
      this.producedTotal += need;
      return out;
    }
  }

  /* ===================================================================== *
   * PLC por forma de onda — plc.py
   * ===================================================================== *
   *  - `_pitch_period`: autocorrelación normalizada en [2 ms, 16 ms] con
   *    umbral 0,35 (plc.py:165-189). Evita el zumbido de ~66 Hz que produce
   *    repetir un grano de 20 ms con salto fijo.
   *  - repetición con overlap-add y ventana Hann normalizada por su suma
   *    (plc.py:196-231).
   *  - desvanecimiento multiplicativo clip(1 - b/max, 0, 1) sobre TODA la
   *    ocultación acumulada (plc.py:243, 278).
   *  - presupuesto: el audio real repaga 2 muestras por cada muestra oculta
   *    (plc.py:131, 290, 316).
   *  - crossfade de reanudación (plc.py:294-308).
   */
  class WaveformPLC {
    constructor(outputRate, crossfadeMs = 5, maxConcealMs = 60) {
      this.rate = outputRate;
      this.cf = Math.max(1, Math.round((outputRate * crossfadeMs) / 1000));
      this.maxN = Math.max(1, Math.round((outputRate * maxConcealMs) / 1000));
      this.maxConcealMs = maxConcealMs;
      this.active = false;
      this.history = new Int16Array(0);
      this.budget = 0;
      this.pending = new Int16Array(0);
      this.pendingOff = 0;
      this.lastPeriod = 0;
      this.lastPitchSynced = false;
    }

    reset() {
      this.active = false;
      this.history = new Int16Array(0);
      this.budget = 0;
      this.pending = new Int16Array(0);
      this.pendingOff = 0;
    }

    /** Autocorrelación normalizada sobre [2 ms, 16 ms] (plc.py:165-189). */
    _pitchPeriod(x) {
      const n = x.length;
      const minLag = Math.max(2, Math.floor(0.002 * this.rate));
      const maxLag = Math.min(n - 1, Math.floor(0.016 * this.rate));
      if (maxLag <= minLag) return 0;
      let e0 = 0;
      for (let i = 0; i < n; i++) e0 += x[i] * x[i];
      if (e0 <= 0) return 0;
      let bestLag = 0;
      let bestAc = 0.35;                       // umbral de plc.py:184
      for (let lag = minLag; lag <= maxLag; lag++) {
        let ac = 0;
        for (let i = 0; i + lag < n; i++) ac += x[i] * x[i + lag];
        ac /= e0;
        if (ac > bestAc) { bestAc = ac; bestLag = lag; }
      }
      return bestLag;
    }

    /** Guarda el final del audio real para poder repetirlo (plc.py history). */
    observe(y) {
      const keep = Math.min(y.length, Math.round(0.032 * this.rate));
      if (keep <= 0) return;
      const h = new Int16Array(keep);
      h.set(y.subarray(y.length - keep));
      this.history = h;
    }

    /** Audio real tras una ocultación: repaga presupuesto y reengancha. */
    resume(y) {
      this.budget = Math.max(0, this.budget - y.length * 2);   // plc.py:316
      if (this.budget === 0) this.active = false;
      if (this.pendingOff < this.pending.length) {
        const avail = this.pending.length - this.pendingOff;
        const n = Math.min(avail, y.length, this.cf);
        for (let i = 0; i < n; i++) {
          const a = n === 1 ? 1 : i / (n - 1);
          const tail = this.pending[this.pendingOff + i];
          y[i] = Math.round(tail * (1 - a) + y[i] * a);
        }
        this.pendingOff += n;
        if (this.pendingOff >= this.pending.length) this.pending = new Int16Array(0);
      }
      this.observe(y);
    }

    /** Repite el último grano real con OLA durante `n` muestras. */
    conceal(n) {
      n = Math.max(0, n | 0);
      const out = new Int16Array(n);
      if (n > 0 && this.history.length >= this.cf * 2) {
        const grain = this.history;
        const size = grain.length;
        const period = this._pitchPeriod(grain);
        const synched = period > 0 && 2 * period <= size;
        const hop = synched ? period : Math.max(1, size - this.cf);
        const wLen = Math.max(2, Math.min(hop, size));
        const acc = new Float64Array(n);
        const cnt = new Float64Array(n);
        let written = 0;
        while (written < n) {
          const src = written % hop;
          const span = Math.min(wLen, n - written);
          for (let i = 0; i < span; i++) {
            const w = 0.5 * (1 - Math.cos((2 * Math.PI * i) / wLen)); // Hann
            const acc2 = written + i;
            acc[acc2] += grain[(src + i) % size] * w;
            cnt[acc2] += w;
          }
          written += hop;
        }
        // fade-out global de la ocultación acumulada (plc.py:243)
        const base = this.budget;
        for (let i = 0; i < n; i++) {
          const fade = Math.max(0, Math.min(1, 1 - (base + i) / this.maxN));
          const v = cnt[i] > 0 ? (acc[i] / cnt[i]) * fade : 0;
          out[i] = Math.max(-32768, Math.min(32767, Math.round(v)));
        }
        this.lastPeriod = period;
        this.lastPitchSynced = synched;
      }
      this.budget += n;
      this.active = true;
      this.pending = out;
      this.pendingOff = 0;
      return out;
    }
  }

  /* ===================================================================== *
   * Corrección de deriva por empalme de silencios — plc.py
   * ===================================================================== */
  function bestSilenceIndex(x, width, threshold) {
    let best = -1;
    let bestE = Infinity;
    for (let i = 0; i + width <= x.length; i++) {
      let e = 0;
      for (let j = i; j < i + width; j++) e += x[j] * x[j];
      if (e < bestE) { bestE = e; best = i; }
    }
    // test de energía (plc.py:70-79)
    if (best >= 0 && bestE > threshold * threshold * width) return -1;
    return best;
  }

  /** Quita `n` muestras de la ventana de silencio más silenciosa. */
  function spliceSilence(x, n, threshold, cf) {
    if (!x || x.length < n + cf) return x;
    const width = Math.min(x.length, Math.max(n, Math.floor(x.length * 0.5)));
    const idx = bestSilenceIndex(x, width, threshold);
    if (idx < 0) return x;
    const cfN = Math.min(cf, idx, x.length - idx - n);
    if (cfN <= 0) return x;
    const out = new Int16Array(x.length - n);
    out.set(x.subarray(0, idx), 0);
    out.set(x.subarray(idx + n + cfN), idx + cfN);
    // crossfade de `cfN` muestras alrededor del empalme
    const from = idx + cfN;
    for (let i = 0; i < cfN; i++) {
      const a = i / cfN;
      out[idx + i] = (x[idx + n + i] * (1 - a) + x[from + i] * a) | 0;
    }
    return out;
  }

  /** Duplica `n` muestras de la ventana de silencio más silenciosa. */
  function duplicateSilence(x, n, threshold, cf) {
    if (!x || x.length < n + cf) return x;
    const width = Math.min(x.length, Math.max(n, Math.floor(x.length * 0.5)));
    const idx = bestSilenceIndex(x, width, threshold);
    if (idx < 0) return x;
    const cfN = Math.min(cf, Math.max(0, idx - cf), Math.max(0, x.length - idx - n - cf));
    if (cfN <= 0) return x;
    const out = new Int16Array(x.length + n);
    out.set(x.subarray(0, idx + n), 0);
    out.set(x.subarray(idx + n), idx + n + n);
    const start = idx + n - cfN;
    for (let i = 0; i < cfN; i++) {
      const a = i / cfN;
      out[start + i] = (x[idx + i] * (1 - a) + x[idx + n + i] * a) | 0;
    }
    return out;
  }

  /* ===================================================================== *
   * Generador de señal de prueba
   * ===================================================================== */
  class TestSignal {
    constructor(rate) {
      this.rate = rate;
      this.t = 0;
      this.kind = 'voz';
      this.phase = 0;
      this.lfo = 0;
      this.noiseState = 0;
    }

    setKind(k) { this.kind = k; }

    /** Rellena `n` muestras int16 mono. */
    render(n, out) {
      const r = this.rate;
      const sr = this.rate;
      for (let i = 0; i < n; i++) {
        const t = this.t / sr;
        let v = 0;
        switch (this.kind) {
          case 'silencio':
            v = 0;
            break;
          case 'voz': {
            // fuente glotal tipo pulso + formantes + envolvente silábica
            this.lfo += 1 / sr;
            const syl = Math.max(0, Math.sin(this.lfo * Math.PI * 2 * 3.1));
            const f0 = 110 + 18 * Math.sin(this.lfo * Math.PI * 2 * 0.7);
            this.phase += (f0 / sr) * (1 + 0.6 * syl);
            const ph = this.phase - Math.floor(this.phase);
            const glottal =
              0.6 * Math.sin(2 * Math.PI * ph) +
              0.3 * Math.sin(4 * Math.PI * ph) +
              0.15 * Math.sin(6 * Math.PI * ph);
            const breath = this._noise() * 0.05;
            v = (glottal * 0.55 + breath) * (0.25 + 0.75 * syl);
            break;
          }
          case 'musica': {
            // arpegio + bajo + percusión: ancho de banda alto y transitorios
            const notes = [220, 277.18, 329.63, 440, 329.63, 277.18];
            const step = Math.floor(t * 6) % notes.length;
            const f = notes[step];
            const env = Math.exp(-((t * 6) % 1) * 3.2);
            v = 0.45 * Math.sin(2 * Math.PI * f * t) +
                0.22 * Math.sin(2 * Math.PI * f * 2 * t) * env +
                0.3 * Math.sin(2 * Math.PI * 55 * t);
            v *= 0.35 + 0.65 * env;
            v += this._noise() * 0.04 * Math.exp(-((t * 6) % 1) * 12);
            break;
          }
          case 'sweep': {
            const f = 80 * Math.pow(400, (t % 2) / 2);
            v = 0.5 * Math.sin(2 * Math.PI * f * t);
            break;
          }
          case 'ruido':
          default:
            v = this._noise() * 0.5;
            break;
        }
        out[i] = Math.max(-32768, Math.min(32767, Math.round(v * 20000)));
      }
      this.t += n;
      return out;
    }

    _noise() {
      // ruido rosero aproximado (3 polos)
      const w = Math.random() * 2 - 1;
      this.noiseState = 0.997 * this.noiseState + 0.029 * w;
      return this.noiseState * 3.2;
    }
  }

  /* ===================================================================== *
   * FFT (radix-2 in-place) para el espectrograma
   * ===================================================================== */
  function fft(re, im) {
    const n = re.length;
    for (let i = 1, j = 0; i < n; i++) {
      let bit = n >> 1;
      for (; j & bit; bit >>= 1) j ^= bit;
      j ^= bit;
      if (i < j) {
        let t = re[i]; re[i] = re[j]; re[j] = t;
        t = im[i]; im[i] = im[j]; im[j] = t;
      }
    }
    for (let len = 2; len <= n; len <<= 1) {
      const ang = (-2 * Math.PI) / len;
      const wr = Math.cos(ang);
      const wi = Math.sin(ang);
      for (let i = 0; i < n; i += len) {
        let cr = 1, ci = 0;
        for (let k = 0; k < len / 2; k++) {
          const ur = re[i + k], ui = im[i + k];
          const vr = re[i + k + len / 2] * cr - im[i + k + len / 2] * ci;
          const vi = re[i + k + len / 2] * ci + im[i + k + len / 2] * cr;
          re[i + k] = ur + vr; im[i + k] = ui + vi;
          re[i + k + len / 2] = ur - vr; im[i + k + len / 2] = ui - vi;
          const ncr = cr * wr - ci * wi;
          ci = cr * wi + ci * wr;
          cr = ncr;
        }
      }
    }
  }

  /** Magnitudes en dBFS de una ventana Hann. */
  function spectrumDb(samples, size) {
    const re = new Float32Array(size);
    const im = new Float32Array(size);
    const off = Math.max(0, samples.length - size);
    for (let i = 0; i < size; i++) {
      const w = 0.5 * (1 - Math.cos((2 * Math.PI * i) / (size - 1)));
      re[i] = (samples[off + i] || 0) / 32768 * w;
    }
    fft(re, im);
    const half = size >> 1;
    const out = new Float32Array(half);
    for (let i = 0; i < half; i++) {
      const m = Math.sqrt(re[i] * re[i] + im[i] * im[i]) / (half * 0.5);
      out[i] = 20 * Math.log10(Math.max(m, 1e-7));
    }
    return out;
  }

  MS.DSP = {
    Resampler, WaveformPLC, spliceSilence, duplicateSilence, bestSilenceIndex,
    TestSignal, fft, spectrumDb, gcd, PPM_DEN,
  };
})(typeof window !== 'undefined' ? window : globalThis);