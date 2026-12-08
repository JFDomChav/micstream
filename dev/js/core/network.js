/* =========================================================================
 * MicStream · dev/core/network.js
 * -------------------------------------------------------------------------
 * Modelo de una ruta WiFi LAN real: latencia base, jitter gaussiano, pérdida
 * en ráfagas, reordenación y deriva de reloj entre emisor y receptor.
 *
 * La deriva NO va aquí: modela el reloj del teléfono (SystemClock) frente al
 * del PC, y por eso la lleva el orquestador (`sim.js`) que es quien mueve los
 * dos relojes.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});

  /** Perfiles aproximados de una red doméstica/oficina. `burst` = probabilidad
   *  de iniciar un desvanecimiento por SEGUNDO (no por paquete). */
  const PROFILES = {
    ideal:     { base: 3,  jitter: 1,   loss: 0.0, reorder: 0.0,  burst: 0.000, label: 'Ideal (mismo switch)' },
    wifi5:     { base: 12, jitter: 4,   loss: 0.2, reorder: 0.15, burst: 0.012, label: 'WiFi 5 GHz tranquilo' },
    wifiBusy:  { base: 22, jitter: 14,  loss: 1.6, reorder: 0.8,  burst: 0.055, label: 'WiFi 5 GHz saturado' },
    wifi24:    { base: 38, jitter: 26,  loss: 3.4, reorder: 1.5,  burst: 0.090, label: 'WiFi 2,4 GHz con ruido' },
    movil:     { base: 55, jitter: 45,  loss: 2.2, reorder: 2.0,  burst: 0.060, label: 'Red móvil / 4G' },
    malo:      { base: 90, jitter: 85,  loss: 8.0, reorder: 4.0,  burst: 0.160, label: 'Mala conexión' },
  };

  function gauss() {
    let u = 0, v = 0;
    while (u === 0) u = Math.random();
    while (v === 0) v = Math.random();
    return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
  }

  class Network {
    constructor() {
      this.base = PROFILES.wifi5.base;
      this.jitter = PROFILES.wifi5.jitter;
      this.loss = PROFILES.wifi5.loss / 100;
      this.reorder = PROFILES.wifi5.reorder / 100;
      this.burst = PROFILES.wifi5.burst;
      this.burstUntil = -1;
      this.profile = 'wifi5';

      this.queue = [];        // datagramas en vuelo, ordenados por llegada
      this.inFlight = 0;
      this.sent = 0;
      this.lost = 0;
      this.reordered = 0;
      this.delayHist = new Float32Array(512);
      this.delayIdx = 0;
      this.history = [];      // últimas latencias para la gráfica
      this.enabled = true;
      this.currentDt = 5;
    }

    tick(dtMs) { this.currentDt = dtMs; }

    applyProfile(name) {
      const p = PROFILES[name];
      if (!p) return;
      this.profile = name;
      this.base = p.base;
      this.jitter = p.jitter;
      this.loss = p.loss / 100;
      this.reorder = p.reorder / 100;
      this.burst = p.burst;          // por segundo
    }

    reset() {
      this.queue.length = 0;
      this.sent = 0;
      this.lost = 0;
      this.reordered = 0;
      this.burstUntil = -1;
      this.history.length = 0;
    }

    _inBurst(t) { return t < this.burstUntil; }

    /** Latencia de un solo sentido, en ms. */
    oneWay(t) {
      let d = this.base + Math.abs(gauss()) * this.jitter;
      if (this.reorder > 0 && Math.random() < this.reorder) {
        // reordenación: el paquete se retrasa más que un paquete entero
        d += this.jitter * 3 + Math.random() * this.base * 0.6;
      }
      return Math.max(0.05, d);
    }

    /** Encola un datagrama. Devuelve la info del envío (o null si se perdió). */
    send(packet, meta, now, dtMs = 5) {
      if (!this.enabled) {
        this.sent++;
        return { ...meta, arrival: now + 1, oneWay: 1, lost: false };
      }
      this.sent++;

      if (this.burst > 0 && !this._inBurst(now) &&
          Math.random() < (this.burst * (dtMs === undefined ? this.currentDt : dtMs)) / 1000) {
        this.burstUntil = now + 120 + Math.random() * 700;   // desvanecimiento
      }
      const dropping = this._inBurst(now) || Math.random() < this.loss;

      const oneWay = this.oneWay(now);
      if (dropping) {
        this.lost++;
        meta.lost = true;
        meta.oneWay = oneWay;
        return null;                       // se pierde: nunca llega
      }
      this.delayHist[this.delayIdx] = oneWay;
      this.delayIdx = (this.delayIdx + 1) % this.delayHist.length;
      return { ...meta, oneWay, arrival: now + oneWay, lost: false };
    }

    /** Extrae todo lo que ya debe haber llegado en `now`. */
    deliver(now) {
      const out = [];
      while (this.queue.length && this.queue[0].arrival <= now) {
        out.push(this.queue.shift());
        this.inFlight--;
      }
      return out;
    }

    push(item) {
      // Inserción ordenada por hora de llegada: el orden de entrega sale solo,
      // y así el reordenamiento real de la red se ve en la interfaz.
      let lo = 0, hi = this.queue.length;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (this.queue[mid].arrival <= item.arrival) lo = mid + 1; else hi = mid;
      }
      this.queue.splice(lo, 0, item);
      this.inFlight++;
      this.history.push(item.oneWay);
      if (this.history.length > 4000) this.history.splice(0, 2000);
    }

    meanDelay() {
      let s = 0, n = 0;
      for (let i = 0; i < this.delayHist.length; i++) { if (this.delayHist[i] > 0) { s += this.delayHist[i]; n++; } }
      return n ? s / n : 0;
    }

    p95Delay() {
      const a = Array.from(this.delayHist).filter(v => v > 0).sort((x, y) => x - y);
      if (!a.length) return 0;
      return a[Math.min(a.length - 1, Math.floor(a.length * 0.95))];
    }

    /** Envía el datagrama de feedback del PC al teléfono. */
    sendFeedback(bytes, now) {
      const d = this.oneWay(now);
      if (Math.random() < this.loss * 0.5) return null;   // el feedback también se pierde
      return { bytes, arrival: now + d, oneWay: d };
    }
  }

  MS.Network = { Network, PROFILES, gauss };
})(typeof window !== 'undefined' ? window : globalThis);