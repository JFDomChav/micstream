/* =========================================================================
 * MicStream · dev/ui/charts.js
 * Gráficas en canvas: series temporales, buffer de jitter, latencia,
 * forma de onda y espectrograma.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});

  const C = {
    bg: '#0b1017',
    grid: '#141d28',
    gridSoft: '#0f1620',
    axis: '#3d4f68',
    text: '#5b6a7d',
    cyan: '#35d6e6',
    amber: '#ffb340',
    green: '#4ade80',
    red: '#ff5d6c',
    violet: '#a78bfa',
    blue: '#5aa9ff',
  };

  /** Ajusta el backing store al tamaño CSS y al devicePixelRatio. */
  function fit(canvas) {
    const dpr = Math.min(2, root.devicePixelRatio || 1);
    const w = canvas.clientWidth || canvas.parentElement.clientWidth || 600;
    const h = parseInt(canvas.getAttribute('height'), 10) || canvas.clientHeight || 200;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    canvas.style.height = h + 'px';
    const ctx = canvas.getContext('2d');
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return { ctx, w, h };
  }

  function roundRect(ctx, x, y, w, h, r) {
    const rr = Math.min(r, w / 2, h / 2);
    ctx.beginPath();
    ctx.moveTo(x + rr, y);
    ctx.arcTo(x + w, y, x + w, y + h, rr);
    ctx.arcTo(x + w, y + h, x, y + h, rr);
    ctx.arcTo(x, y + h, x, y, rr);
    ctx.arcTo(x, y, x + w, y, rr);
    ctx.closePath();
  }

  /** Serie temporal con buffer circular. */
  class Series {
    constructor(cap, initial) {
      this.cap = cap;
      this.t = [];
      this.v = [];
      if (initial) for (let i = initial - 1; i >= 0; i--) { this.t.push(-i); this.v.push(NaN); }
    }
    push(t, v) {
      this.t.push(t); this.v.push(v);
      if (this.t.length > this.cap) { this.t.shift(); this.v.shift(); }
    }
    last() { return this.v.length ? this.v[this.v.length - 1] : NaN; }
    get length() { return this.t.length; }
    span() {
      if (!this.t.length) return [0, 1];
      return [this.t[0], this.t[this.t.length - 1]];
    }
  }

  /**
   * Dibuja varias series en un mismo eje temporal.
   * bands: [{from, to, color}] bandas horizontales de referencia
   * lines: [{y, color, label, dash}]
   */
  function timePlot(canvas, series, opts) {
    const { ctx, w, h } = fit(canvas);
    const padL = opts.padL === undefined ? 44 : opts.padL;
    const padR = 10;
    const padT = 10;
    const padB = 18;
    const iw = w - padL - padR;
    const ih = h - padT - padB;

    let tMin = opts.tMin !== undefined ? opts.tMin : Infinity;
    let tMax = opts.tMax !== undefined ? opts.tMax : -Infinity;
    for (const s of series) {
      if (!s.t.length) continue;
      tMin = Math.min(tMin, s.t[0]);
      tMax = Math.max(tMax, s.t[s.t.length - 1]);
    }
    if (!isFinite(tMin)) { tMin = 0; tMax = 1; }
    if (tMax - tMin < 1e-6) tMax = tMin + 1;

    let vMin = opts.vMin !== undefined ? opts.vMin : Infinity;
    let vMax = opts.vMax !== undefined ? opts.vMax : -Infinity;
    if (opts.autoY) {
      for (const s of series) {
        for (const v of s.v) {
          if (!isFinite(v)) continue;
          if (v < vMin) vMin = v;
          if (v > vMax) vMax = v;
        }
      }
      if (!isFinite(vMin)) { vMin = 0; vMax = 1; }
      const pad = (vMax - vMin) * 0.15 || 1;
      vMin -= pad; vMax += pad;
      if (opts.yFloor !== undefined && vMin < opts.yFloor) vMin = opts.yFloor;
    } else {
      vMin = opts.vMin === undefined ? 0 : opts.vMin;
      vMax = opts.vMax === undefined ? 1 : opts.vMax;
    }

    const X = (t) => padL + ((t - tMin) / (tMax - tMin)) * iw;
    const Y = (v) => padT + ih - ((v - vMin) / (vMax - vMin)) * ih;

    ctx.fillStyle = C.bg;
    ctx.fillRect(0, 0, w, h);

    // bandas
    for (const b of opts.bands || []) {
      const y0 = Y(Math.min(b.to, vMax));
      const y1 = Y(Math.max(b.from, vMin));
      ctx.fillStyle = b.color;
      ctx.fillRect(padL, y0, iw, Math.max(1, y1 - y0));
    }

    // rejilla
    ctx.strokeStyle = C.gridSoft;
    ctx.lineWidth = 1;
    ctx.beginPath();
    const ticks = 4;
    for (let i = 0; i <= ticks; i++) {
      const y = Math.round(padT + (ih * i) / ticks) + 0.5;
      ctx.moveTo(padL, y); ctx.lineTo(w - padR, y);
    }
    ctx.stroke();

    // marcas de referencia
    for (const l of opts.lines || []) {
      if (l.y < vMin || l.y > vMax) continue;
      const y = Math.round(Y(l.y)) + 0.5;
      ctx.save();
      ctx.strokeStyle = l.color;
      ctx.setLineDash(l.dash || [4, 4]);
      ctx.beginPath(); ctx.moveTo(padL, y); ctx.lineTo(w - padR, y); ctx.stroke();
      ctx.restore();
      if (l.label) {
        ctx.fillStyle = l.color;
        ctx.font = '10px ui-monospace, monospace';
        ctx.textAlign = 'left';
        ctx.fillText(l.label, padL + 4, y - 3);
      }
    }

    // eje Y
    ctx.fillStyle = C.text;
    ctx.font = '10px ui-monospace, monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    for (let i = 0; i <= ticks; i++) {
      const v = vMax - ((vMax - vMin) * i) / ticks;
      ctx.fillText(opts.fmtY ? opts.fmtY(v) : v.toFixed(0), padL - 6, padT + (ih * i) / ticks);
    }

    // eje X (tiempo relativo)
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    for (let i = 0; i <= 4; i++) {
      const t = tMin + ((tMax - tMin) * i) / 4;
      ctx.fillText(((t - (opts.tNow || tMax)) / 1000).toFixed(1) + 's', X(t), padT + ih + 5);
    }

    // series
    for (const s of series) {
      if (s.t.length < 2) continue;
      ctx.strokeStyle = s.color;
      ctx.lineWidth = s.width || 1.6;
      ctx.save();
      if (s.dash) ctx.setLineDash(s.dash);
      ctx.beginPath();
      let started = false;
      for (let i = 0; i < s.t.length; i++) {
        const v = s.v[i];
        if (!isFinite(v)) { started = false; continue; }
        const x = X(s.t[i]);
        const y = Y(v);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
      ctx.restore();

      // punto final
      for (let i = s.t.length - 1; i >= 0; i--) {
        if (isFinite(s.v[i])) {
          ctx.fillStyle = s.color;
          ctx.beginPath();
          ctx.arc(X(s.t[i]), Y(s.v[i]), 2.6, 0, Math.PI * 2);
          ctx.fill();
          break;
        }
      }
    }

    // leyenda
    let lx = padL + 8;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.font = '10px ui-monospace, monospace';
    for (const s of series) {
      if (!s.label) continue;
      ctx.fillStyle = s.color;
      ctx.fillRect(lx, padT + 3, 8, 2.5);
      ctx.fillStyle = C.text;
      ctx.fillText(s.label, lx + 12, padT - 1);
      lx += ctx.measureText(s.label).width + 30;
    }
  }

  /** Jitter buffer: una casilla por seq, coloreada por su destino. */
  function jitterPlot(canvas, rows, info) {
    const { ctx, w, h } = fit(canvas);
    ctx.fillStyle = C.bg;
    ctx.fillRect(0, 0, w, h);

    const padL = 66, padR = 12, padT = 34, padB = 18;
    const iw = w - padL - padR;
    const cols = info.cols || rows.length;
    const cw = iw / cols;
    const ch = Math.max(14, Math.min(30, (h - padT - padB) / 2 - 8));

    // línea de tiempo
    const spanMs = info.windowMs || 400;
    ctx.strokeStyle = C.grid;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(padL, padT - 8.5); ctx.lineTo(w - padR, padT - 8.5);
    ctx.stroke();

    // objetivo de relleno
    if (info.fillSeq !== undefined && info.firstSeq !== undefined) {
      const x = padL + (info.fillSeq - info.firstSeq + 0.5) * cw;
      ctx.strokeStyle = C.amber;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(x, padT - 12); ctx.lineTo(x, h - padB + 4);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = C.amber;
      ctx.font = '10px ui-monospace, monospace';
      ctx.textAlign = 'left';
      ctx.textBaseline = 'bottom';
      ctx.fillText('relleno objetivo (' + info.fill + ' paq.)', x + 5, padT - 14);
    }

    for (let i = 0; i < rows.length; i++) {
      const r = rows[i];
      const x = padL + (i % cols) * cw;
      const y = padT + (r.row === 1 ? ch + 12 : 0);
      const bw = Math.max(2, cw - 2);
      ctx.fillStyle = r.color;
      roundRect(ctx, x, y, bw, ch, 3);
      ctx.fill();
      if (r.border) { ctx.strokeStyle = r.border; ctx.lineWidth = 1; ctx.stroke(); }
      if (r.dup) {
        ctx.fillStyle = C.violet;
        ctx.fillRect(x + 1, y + ch - 3, bw - 2, 2);
      }
      if (cw > 20 && r.label) {
        ctx.fillStyle = r.textColor || C.text;
        ctx.font = '9px ui-monospace, monospace';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(r.label, x + bw / 2, y + ch / 2);
      }
    }

    // eje de seq
    ctx.fillStyle = C.text;
    ctx.font = '10px ui-monospace, monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    ctx.fillText('seq ' + info.firstSeq, padL - 6, padT + ch / 2);
    ctx.fillText('seq ' + (info.firstSeq + cols - 1), padL - 6, padT + ch + 12 + ch / 2);

    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillStyle = C.axis;
    ctx.fillText('estado del paquete', padL, padT - 15);
    ctx.fillText('muestras ocultadas por el PLC', padL, padT + ch + 9);

    ctx.fillStyle = C.text;
    ctx.fillText(info.title || '', padL, 2);
    if (info.note) {
      ctx.fillStyle = C.axis;
      ctx.textAlign = 'right';
      ctx.fillText(info.note, w - padR, 2);
      ctx.textAlign = 'left';
    }
    void spanMs;
  }

  /**
   * Búfer triple del emisor (tres ranuras en ciclo) y ensamblado del
   * receptor: cada paquete que llega se concatena al flujo de salida.
   */
  function triplePlot(canvas, info) {
    const { ctx, w, h } = fit(canvas);
    ctx.fillStyle = C.bg;
    ctx.fillRect(0, 0, w, h);

    const padL = 16, padR = 16, padT = 26, padB = 48;
    const blockW = Math.max(190, Math.min(340, (w - padL - padR) * 0.40));
    const barTop = padT + 20;
    const barH = Math.max(60, h - padT - padB - 28);
    const baseline = barTop + barH;

    ctx.font = '10px ui-monospace, monospace';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillStyle = C.axis;
    ctx.fillText('EMISOR · búfer triple · 3 ranuras', padL, 2);
    ctx.textAlign = 'right';
    ctx.fillStyle = C.text;
    ctx.fillText(info.seals + ' paquetes cerrados · ' + info.wraps + ' vueltas completas', w - padR, 2);

    // ------------------------------------------------------------ ranuras
    const gap = 18;
    const bw = (blockW - gap * 2) / 3;
    for (let i = 0; i < 3; i++) {
      const s = info.slots[i];
      const x = padL + i * (bw + gap);
      const active = i === info.writeIndex;
      const y = baseline - s.ratio * barH;

      ctx.strokeStyle = C.grid;
      ctx.lineWidth = 1;
      ctx.strokeRect(x + 0.5, barTop + 0.5, bw - 1, barH - 1);

      if (s.ratio > 0) {
        ctx.fillStyle = active ? 'rgba(53,214,230,0.32)' : 'rgba(53,214,230,0.12)';
        ctx.fillRect(x + 1, y, bw - 2, baseline - y - 1);
        ctx.fillStyle = active ? C.cyan : '#2b6a78';
        ctx.fillRect(x + 1, y - 1, bw - 2, 2);       // frente de escritura
      }

      // destello de "recién sellada": la ranura se vació al convertirse en
      // paquete, así que se apaga durante un periodo de ranura.
      const cycleMs = (info.capacity / info.rate) * 1000;
      const sealA = s.ratio === 0 && s.ageMs < cycleMs ? 1 - s.ageMs / cycleMs : 0;
      if (sealA > 0) {
        ctx.fillStyle = 'rgba(74,222,128,' + (0.16 * sealA).toFixed(3) + ')';
        ctx.fillRect(x + 1, barTop, bw - 2, barH - 1);
        ctx.fillStyle = 'rgba(74,222,128,' + (0.8 * sealA).toFixed(3) + ')';
        ctx.fillRect(x + 1, barTop, bw - 2, 3);
      }

      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.font = '600 12px ui-monospace, monospace';
      ctx.fillStyle = active ? '#e8f3fb' : C.text;
      ctx.fillText(Math.round(s.ratio * 100) + ' %', x + bw / 2, barTop + 20);
      ctx.font = '9.5px ui-monospace, monospace';
      ctx.fillStyle = active ? C.cyan : '#41505f';
      ctx.fillText(s.ms.toFixed(1) + ' ms', x + bw / 2, barTop + 34);
      if (sealA > 0) {
        ctx.font = '9px ui-monospace, monospace';
        ctx.fillStyle = 'rgba(74,222,128,' + (0.85 * sealA).toFixed(3) + ')';
        ctx.fillText('→ paquete', x + bw / 2, barTop + 48);
      }

      ctx.font = '10px ui-monospace, monospace';
      ctx.fillStyle = active ? C.amber : C.text;
      ctx.fillText('ranura ' + (i + 1), x + bw / 2, baseline + 10);

      if (active) {                                   // puntero de escritura
        ctx.fillStyle = C.amber;
        ctx.beginPath();
        ctx.moveTo(x + bw / 2 - 5, barTop - 9);
        ctx.lineTo(x + bw / 2 + 5, barTop - 9);
        ctx.lineTo(x + bw / 2, barTop - 2);
        ctx.closePath();
        ctx.fill();
      }
    }

    // flechas del ciclo y de la vuelta a empezar
    ctx.strokeStyle = C.axis;
    ctx.lineWidth = 1;
    ctx.font = '9px ui-monospace, monospace';
    for (let i = 0; i < 2; i++) {
      const x0 = padL + (i + 1) * bw + i * gap;
      const x1 = x0 + gap;
      const y = baseline + 10;
      ctx.beginPath();
      ctx.moveTo(x0 + 2, y); ctx.lineTo(x1 - 4, y);
      ctx.stroke();
      arrowHead(ctx, x1 - 4, y, 1, 0);
    }
    const c0 = padL + bw / 2;
    const c2 = padL + 2 * (bw + gap) + bw / 2;
    const yBack = baseline + 24;
    ctx.setLineDash([3, 3]);
    ctx.strokeStyle = '#2f4a3a';
    ctx.beginPath();
    ctx.moveTo(c2, baseline + 16); ctx.lineTo(c2, yBack); ctx.lineTo(c0, yBack);
    ctx.stroke();
    ctx.setLineDash([]);
    arrowHead(ctx, c0, yBack, 0, -1);
    ctx.fillStyle = '#2f7a52';
    ctx.textAlign = 'center';
    ctx.fillText('al llenar la 3 se vuelve a la 1', (c0 + c2) / 2, yBack + 4);

    // -------------------------------------------------- flecha del paquete
    const ax0 = padL + blockW + 16;
    const ax1 = ax0 + 62;
    const ay = barTop + barH / 2;
    ctx.strokeStyle = C.cyan;
    ctx.lineWidth = 1.4;
    ctx.beginPath(); ctx.moveTo(ax0, ay); ctx.lineTo(ax1, ay); ctx.stroke();
    arrowHead(ctx, ax1, ay, 1, 0);
    ctx.font = '9.5px ui-monospace, monospace';
    ctx.fillStyle = C.cyan;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'bottom';
    ctx.fillText('llena ⇒', (ax0 + ax1) / 2, ay - 6);
    ctx.fillStyle = C.text;
    ctx.textBaseline = 'top';
    ctx.fillText('paquete', (ax0 + ax1) / 2, ay + 6);
    ctx.fillStyle = C.axis;
    ctx.fillText('AES-GCM + UDP', (ax0 + ax1) / 2, ay + 20);

    // -------------------------------------------- ensamblado del receptor
    const sx = ax1 + 22;
    const sw = Math.max(120, w - padR - sx);
    const sh = Math.max(34, barH * 0.42);
    const sy = barTop + barH / 2 - sh / 2;

    ctx.font = '10px ui-monospace, monospace';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillStyle = C.axis;
    ctx.fillText('RECEPTOR · concatenación de los paquetes que llegan', sx, 2);

    ctx.strokeStyle = C.grid;
    ctx.lineWidth = 1;
    ctx.strokeRect(sx + 0.5, sy + 0.5, sw - 1, sh - 1);

    const log = (info.concat || []).slice(-Math.max(8, Math.floor(sw / 14)));
    const total = log.reduce((a, e) => a + e.samples, 0) || 1;
    let x = sx + 1;
    const usable = sw - 2;
    for (let i = 0; i < log.length; i++) {
      const e = log[i];
      const last = i === log.length - 1;
      let seg = (e.samples / total) * usable;
      if (last) seg = sx + sw - 1 - x;              // el último llega al borde
      if (seg <= 0) continue;
      if (e.hole) {
        ctx.fillStyle = '#5a2f47';
        ctx.fillRect(x, sy + 1, seg, sh - 2);
        ctx.fillStyle = '#d08ab8';
        for (let k = 0; k < seg; k += 6) ctx.fillRect(x + k, sy + 1, 2, sh - 2);
      } else {
        const g = ctx.createLinearGradient(x, 0, x + seg, 0);
        g.addColorStop(0, 'rgba(167,139,250,0.18)');
        g.addColorStop(1, 'rgba(167,139,250,0.55)');
        ctx.fillStyle = g;
        ctx.fillRect(x, sy + 1, seg, sh - 2);
      }
      if (seg > 26) {
        ctx.font = '9px ui-monospace, monospace';
        ctx.fillStyle = e.hole ? '#ffd7ee' : '#e6dcff';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(e.hole ? 'PLC' : String(e.seq), x + seg / 2, sy + sh / 2);
      }
      x += seg;
    }

    // borde de reproducción: el audio ya servido sale por la derecha
    ctx.strokeStyle = C.green;
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(sx + sw - 1, sy - 5); ctx.lineTo(sx + sw - 1, sy + sh + 5);
    ctx.stroke();
    ctx.fillStyle = C.green;
    ctx.font = '9px ui-monospace, monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'bottom';
    ctx.fillText('→ sounddevice · 5 ms', sx + sw, sy - 7);

    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillStyle = C.text;
    ctx.fillText(info.concatText + ' ms concatenados · ' + info.concatPending + ' ms esperando en el búfer',
      sx, sy + sh + 8);
    ctx.textAlign = 'left';
    ctx.fillStyle = C.axis;
    ctx.fillText('cada paquete decodificado se pega al final del flujo; los huecos los rellena el PLC',
      sx, sy + sh + 21);
  }

  function arrowHead(ctx, x, y, dx, dy) {
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x - dx * 5 - dy * 3, y - dy * 5 - dx * 3);
    ctx.lineTo(x - dx * 5 + dy * 3, y - dy * 5 + dx * 3);
    ctx.closePath();
    ctx.fillStyle = ctx.strokeStyle;
    ctx.fill();
  }

  /** Forma de onda con marcas de audio generado por el PLC. */
  function waveform(canvas, samples, rate, marks) {
    const { ctx, w, h } = fit(canvas);
    ctx.fillStyle = C.bg;
    ctx.fillRect(0, 0, w, h);

    const padL = 44, padR = 10, padT = 10, padB = 16;
    const iw = w - padL - padR;
    const ih = h - padT - padB;
    const mid = padT + ih / 2;

    // rejilla
    ctx.strokeStyle = C.gridSoft;
    ctx.beginPath();
    ctx.moveTo(padL, Math.round(mid) + 0.5); ctx.lineTo(w - padR, Math.round(mid) + 0.5);
    ctx.stroke();

    // marcas de PLC
    const n = samples.length;
    const msTotal = (n / rate) * 1000;
    for (const m of marks || []) {
      const x0 = padL + (m.start / n) * iw;
      const x1 = padL + ((m.start + m.samples) / n) * iw;
      ctx.fillStyle = 'rgba(176,108,154,0.20)';
      ctx.fillRect(x0, padT, Math.max(1.5, x1 - x0), ih);
    }

    // envolvente
    ctx.strokeStyle = C.cyan;
    ctx.lineWidth = 1;
    ctx.beginPath();
    const per = Math.max(1, Math.floor(n / iw));
    let started = false;
    for (let px = 0; px < iw; px++) {
      let peak = 0;
      const s = px * per;
      for (let i = s; i < Math.min(n, s + per); i++) {
        const v = Math.abs(samples[i]);
        if (v > peak) peak = v;
      }
      const amp = (peak / 32768) * (ih / 2);
      const x = padL + px;
      ctx.moveTo(x, mid - amp);
      ctx.lineTo(x, mid + amp);
      started = true;
    }
    ctx.stroke();
    void started;

    ctx.fillStyle = C.text;
    ctx.font = '10px ui-monospace, monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    ctx.fillText('+1', padL - 6, padT + 4);
    ctx.fillText('0', padL - 6, mid);
    ctx.fillText('−1', padL - 6, padT + ih - 4);

    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    for (let i = 0; i <= 4; i++) {
      const t = (msTotal * i) / 4;
      ctx.fillText(t.toFixed(0) + ' ms', padL + (iw * i) / 4, padT + ih + 3);
    }
    ctx.textAlign = 'left';
    ctx.fillStyle = C.axis;
    ctx.fillText('ventana ' + msTotal.toFixed(0) + ' ms', padL, 0);
  }

  /** Espectrograma en dBFS con paleta termodinámica. */
  const PALETTE = (() => {
    const stops = [
      [0, [8, 12, 24]], [0.25, [30, 40, 92]], [0.5, [22, 110, 130]],
      [0.68, [53, 190, 200]], [0.84, [255, 200, 90]], [1, [255, 90, 80]],
    ];
    const lut = new Uint8Array(256 * 3);
    for (let i = 0; i < 256; i++) {
      const t = i / 255;
      let a = stops[0], b = stops[stops.length - 1];
      for (let s = 0; s < stops.length - 1; s++) {
        if (t >= stops[s][0] && t <= stops[s + 1][0]) { a = stops[s]; b = stops[s + 1]; break; }
      }
      const f = (t - a[0]) / Math.max(1e-6, b[0] - a[0]);
      for (let ch = 0; ch < 3; ch++) {
        lut[i * 3 + ch] = Math.round(a[1][ch] + (b[1][ch] - a[1][ch]) * f);
      }
    }
    return lut;
  })();

  function spectrogram(canvas, history, fftSize, rate) {
    const { ctx, w, h } = fit(canvas);
    ctx.fillStyle = C.bg;
    ctx.fillRect(0, 0, w, h);
    const padL = 40, padR = 10, padT = 10, padB = 20;
    const iw = w - padL - padR;
    const ih = h - padT - padB;

    const cols = history.length;
    if (!cols) return;
    const cw = iw / cols;
    const half = fftSize >> 1;

    ctx.font = '10px ui-monospace, monospace';
    ctx.fillStyle = C.text;
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';

    for (let px = 0; px < iw; px++) {
      const col = Math.min(cols - 1, Math.floor(px / cw));
      const spec = history[col];
      if (!spec) continue;
      for (let py = 0; py < ih; py++) {
        // eje logarítmico de 40 Hz a rate/2
        const f0 = 40 * Math.pow(rate / 2 / 40, 1 - py / ih);
        const f1 = 40 * Math.pow(rate / 2 / 40, 1 - (py + 1) / ih);
        let b0 = Math.round((f0 / (rate / 2)) * half);
        let b1 = Math.round((f1 / (rate / 2)) * half);
        b0 = Math.max(0, Math.min(half - 1, b0));
        b1 = Math.max(b0 + 1, Math.min(half, b1));
        let m = -160;
        for (let b = b0; b < b1; b++) if (spec[b] > m) m = spec[b];
        let idx = Math.round(((m + 100) / 100) * 255);
        idx = Math.max(0, Math.min(255, idx));
        ctx.fillStyle = 'rgb(' + PALETTE[idx * 3] + ',' + PALETTE[idx * 3 + 1] + ',' + PALETTE[idx * 3 + 2] + ')';
        ctx.fillRect(padL + px, padT + py, 1, 1);
      }
    }

    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    for (let i = 0; i <= 4; i++) {
      const f = 40 * Math.pow(rate / 2 / 40, 1 - i / 4);
      ctx.fillStyle = C.text;
      ctx.fillText(f >= 1000 ? (f / 1000).toFixed(1) + 'k' : f.toFixed(0), padL - 5, padT + (ih * i) / 4);
      ctx.strokeStyle = C.gridSoft;
      ctx.beginPath();
      ctx.moveTo(padL, Math.round(padT + (ih * i) / 4) + 0.5);
      ctx.lineTo(w - padR, Math.round(padT + (ih * i) / 4) + 0.5);
      ctx.stroke();
    }
    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillStyle = C.axis;
    ctx.fillText('Hz (escala log)', padL, 0);
  }

  MS.Charts = { fit, roundRect, timePlot, jitterPlot, waveform, spectrogram, triplePlot, Series, C, PALETTE };
})(typeof window !== 'undefined' ? window : globalThis);