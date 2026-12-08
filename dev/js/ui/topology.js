/* =========================================================================
 * MicStream · dev/ui/topology.js
 * Diagrama animado de la cadena real: captura → cifrado → UDP → jitter →
 * PLC → decodificación → remuestreo → dispositivo, con los paquetes
 * viajando por el cable y el feedback volviendo.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const Ch = MS.Charts;

  const NODES = [
    // --- Android (columna izquierda) ---
    { id: 'mic',   col: 0, y: 0.065, name: 'Micrófono', sub: 'AudioSource.UNPROCESSED', kind: 'cap' },
    { id: 'rec',   col: 0, y: 0.175, name: 'AudioRecord', sub: 'PCM16 mono · 16 chunks', kind: 'cap' },
    { id: 'chunk', col: 0, y: 0.285, name: 'Troceado', sub: 'chunkMs · sin descartes', kind: 'cap' },
    { id: 'tbuf',  col: 0, y: 0.395, name: 'Búfer triple', sub: 'ranuras 1 → 2 → 3 → 1', kind: 'cap' },
    { id: 'codec', col: 0, y: 0.505, name: 'Opus / PCM', sub: 'MediaCodec 128 kbit/s', kind: 'cap' },
    { id: 'crypt', col: 0, y: 0.615, name: 'AES-256-GCM', sub: '23 B cabecera = AAD', kind: 'cap' },
    { id: 'sock',  col: 0, y: 0.725, name: 'audioSocket', sub: 'DatagramSocket.send', kind: 'cap' },
    { id: 'fb',    col: 0, y: 0.900, name: 'fbSocket', sub: 'recibe feedback', kind: 'cap' },

    // --- PC (columna derecha) ---
    { id: 'recv',  col: 1, y: 0.065, name: 'recvfrom(4096)', sub: 'socket AF_INET :5004', kind: 'pc' },
    { id: 'parse', col: 1, y: 0.175, name: 'Descifrar + validar', sub: 'nonce derivado, tag 128 b', kind: 'pc' },
    { id: 'jbuf',  col: 1, y: 0.285, name: 'JitterBuffer', sub: 'capacidad 64 · por seq', kind: 'pc' },
    { id: 'plc',   col: 1, y: 0.395, name: 'PLC por hueco', sub: 'OLA + tono · máx 60 ms', kind: 'pc' },
    { id: 'dec',   col: 1, y: 0.505, name: 'Decodificar', sub: 'Opus → PCM16 48 kHz', kind: 'pc' },
    { id: 'res',   col: 1, y: 0.615, name: 'Remuestreador', sub: 'polyfase 48 taps ±ppm', kind: 'pc' },
    { id: 'cat',   col: 1, y: 0.725, name: 'Concatenar', sub: 'outBuf · 5 ms por bloque', kind: 'pc' },
    { id: 'dev',   col: 1, y: 0.900, name: 'sounddevice', sub: 'bloques de 5 ms', kind: 'pc' },
  ];

  const COL_W = 0.21;        // ancho de cada columna en fracción de ancho
  const NET_X0 = 0.29;
  const NET_X1 = 0.71;

  function pos(node, w, h, padY) {
    const cw = COL_W * w;
    const x = node.col === 0 ? 16 : w - 16 - cw;
    const y = padY + node.y * (h - padY - 34);
    return { x, y, w: cw, h: 44 };
  }

  function draw(canvas, sim, stats) {
    const { ctx, w, h } = Ch.fit(canvas);
    const padY = 22;
    const byId = {};
    for (const n of NODES) byId[n.id] = pos(n, w, h, padY);

    // ---------------------------------------------------------- fondo
    const g = ctx.createLinearGradient(0, 0, 0, h);
    g.addColorStop(0, '#0b1017');
    g.addColorStop(1, '#080c12');
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);

    drawColumnBand(ctx, w, h, 'ANDROID', 'Kotlin · emisor', 0, '#16303a', '#35d6e6');
    drawColumnBand(ctx, w, h, 'PC', 'Python · receptor', 1, '#2a2340', '#a78bfa');
    drawNetBand(ctx, w, h, sim, stats);

    // ---------------------------------------------------------- enlaces
    drawLink(ctx, byId.sock, byId.recv, 'paquetes UDP', sim, stats, '#35d6e6');
    drawLink(ctx, byId.recv, byId.parse);
    drawLink(ctx, byId.parse, byId.jbuf);
    drawLink(ctx, byId.jbuf, byId.plc);
    drawLink(ctx, byId.plc, byId.dec);
    drawLink(ctx, byId.dec, byId.res);
    drawLink(ctx, byId.res, byId.cat);
    drawLink(ctx, byId.cat, byId.dev);
    drawLink(ctx, byId.mic, byId.rec);
    drawLink(ctx, byId.rec, byId.chunk);
    drawLink(ctx, byId.chunk, byId.tbuf);
    drawLink(ctx, byId.tbuf, byId.codec);
    drawLink(ctx, byId.codec, byId.crypt);
    drawLink(ctx, byId.crypt, byId.sock);

    // ---------------------------------------------------------- nodos
    for (const n of NODES) drawNode(ctx, byId[n.id], n, sim, stats);

    // ---------------------------------------------------------- feedback
    drawFeedback(ctx, byId, sim, stats, w, h);

    // ---------------------------------------------------------- paquetes
    drawPackets(ctx, sim, stats, w, h, byId.sock);
  }

  function drawColumnBand(ctx, w, h, title, sub, col, fill, stroke) {
    const cw = COL_W * w;
    const x = col === 0 ? 16 : w - 16 - cw;
    ctx.fillStyle = fill + '22';
    roundRect(ctx, x - 8, 8, cw + 16, h - 16, 10);
    ctx.fill();
    ctx.strokeStyle = fill + '66';
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = stroke;
    ctx.font = '600 10px ui-monospace, monospace';
    ctx.textAlign = col === 0 ? 'left' : 'right';
    ctx.textBaseline = 'top';
    ctx.fillText(title, col === 0 ? x : x + cw, 13);
    ctx.fillStyle = Ch.C.text;
    ctx.font = '9px ui-monospace, monospace';
    ctx.fillText(sub, col === 0 ? x + 30 : x + cw - 34, 13);
  }

  function drawNetBand(ctx, w, h, sim, stats) {
    const x0 = NET_X0 * w;
    const x1 = NET_X1 * w;
    const bw = x1 - x0;

    ctx.save();
    ctx.strokeStyle = '#2a3a4d';
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 5]);
    ctx.beginPath();
    ctx.moveTo(x0, 8); ctx.lineTo(x0, h - 8);
    ctx.moveTo(x1, 8); ctx.lineTo(x1, h - 8);
    ctx.stroke();
    ctx.restore();

    ctx.fillStyle = '#ffb340';
    ctx.font = '600 10px ui-monospace, monospace';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    ctx.fillText('RED · UDP/IPv4', (x0 + x1) / 2, 13);

    // medidores de la red
    const pc = stats.pc;
    const rows = [
      ['un sentido', stats.net.mean.toFixed(1) + ' ms', '#5aa9ff'],
      ['p95', stats.net.p95.toFixed(1) + ' ms', '#5aa9ff'],
      ['pérdida', stats.net.lossPct.toFixed(2) + ' %', stats.net.lossPct > 1 ? '#ff5d6c' : '#4ade80'],
      ['en vuelo', String(stats.net.inFlight), '#8b9bb0'],
      ['duplicados', String(pc.duplicates), '#a78bfa'],
      ['pérdida est.', (pc.loss_bp / 100).toFixed(2) + ' %', pc.loss_bp > 200 ? '#ffb340' : '#8b9bb0'],
    ];
    ctx.font = '10px ui-monospace, monospace';
    ctx.textBaseline = 'middle';
    let y = 58;
    for (const [k, v, c] of rows) {
      ctx.textAlign = 'left';
      ctx.fillStyle = Ch.C.text;
      ctx.fillText(k, x0 + 16, y);
      ctx.textAlign = 'right';
      ctx.fillStyle = c;
      ctx.fillText(v, x1 - 16, y);
      y += 17;
    }

    // redundancia activa
    if (sim.engine.duplicate) {
      ctx.textAlign = 'center';
      ctx.fillStyle = '#ffb340';
      ctx.font = '600 10px ui-monospace, monospace';
      ctx.textBaseline = 'bottom';
      ctx.fillText('▲ REDUNDANCIA ACTIVA', (x0 + x1) / 2, h - 44);
    }
  }

  function roundRect(ctx, x, y, w, h, r) { Ch.roundRect(ctx, x, y, w, h, r); }

  function drawLink(ctx, a, b, label, sim, stats, color) {
    const ax = a.x + a.w / 2;
    const bx = b.x + b.w / 2;
    ctx.save();
    ctx.strokeStyle = color || '#243244';
    ctx.lineWidth = 1.2;
    ctx.beginPath();
    if (a.x < b.x) { ctx.moveTo(a.x + a.w, a.y + a.h / 2); ctx.lineTo(b.x, b.y + b.h / 2); }
    else { ctx.moveTo(a.x, a.y + a.h / 2); ctx.lineTo(b.x + b.w, b.y + b.h / 2); }
    ctx.stroke();
    ctx.restore();
    if (label) {
      ctx.fillStyle = Ch.C.text;
      ctx.font = '9px ui-monospace, monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'bottom';
      ctx.fillText(label, (ax + bx) / 2, (a.y + b.y) / 2 - 5);
    }
    void sim; void stats;
  }

  function drawNode(ctx, p, n, sim, stats) {
    const active = isActive(n, sim, stats);
    const hot = isHot(n, stats);
    const fill = n.kind === 'pc' ? '#141026' : '#0d2028';
    const stroke = active ? (hot ? Ch.C.amber : (n.kind === 'pc' ? '#4c3d80' : '#2b6a78')) : '#1e2836';

    Ch.roundRect(ctx, p.x, p.y, p.w, p.h, 7);
    ctx.fillStyle = fill;
    ctx.fill();
    ctx.strokeStyle = stroke;
    ctx.lineWidth = active ? 1.4 : 1;
    ctx.stroke();

    if (active) {
      ctx.save();
      ctx.shadowColor = hot ? 'rgba(255,179,64,0.55)' : (n.kind === 'pc' ? 'rgba(167,139,250,0.5)' : 'rgba(53,214,230,0.5)');
      ctx.shadowBlur = 12;
      Ch.roundRect(ctx, p.x, p.y, p.w, p.h, 7);
      ctx.stroke();
      ctx.restore();
    }

    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = active ? '#e8f3fb' : '#6f7f92';
    ctx.font = '600 11.5px ui-monospace, monospace';
    ctx.fillText(n.name, p.x + p.w / 2, p.y + 15);

    ctx.fillStyle = Ch.C.text;
    ctx.font = '9px ui-monospace, monospace';
    ctx.fillText(n.sub, p.x + p.w / 2, p.y + 30);

    // medidores dentro del nodo
    meter(ctx, p, n.id, sim, stats);
  }

  function meter(ctx, p, id, sim, stats) {
    const pc = stats.pc;
    if (id === 'jbuf') {
      const target = Math.max(pc.jitter_fill, 1);
      const max = 8;
      const w = (p.w - 20) * Math.min(1, pc.buffer / max);
      ctx.fillStyle = '#0a1219';
      ctx.fillRect(p.x + 10, p.y + p.h + 5, p.w - 20, 4);
      ctx.fillStyle = Ch.C.cyan;
      ctx.fillRect(p.x + 10, p.y + p.h + 5, w, 4);
      const tx = p.x + 10 + ((p.w - 20) * Math.min(1, target / max));
      ctx.fillStyle = Ch.C.amber;
      ctx.fillRect(tx - 1, p.y + p.h + 3, 2, 8);
    } else if (id === 'tbuf') {
      // tres ranuras: la activa se llena, las otras esperan su turno
      const tb = stats.sender.triple;
      const gap = 5;
      const bw = (p.w - 24 - gap * 2) / 3;
      for (let i = 0; i < 3; i++) {
        const x = p.x + 12 + i * (bw + gap);
        const y = p.y + p.h + 4;
        const r = tb ? tb.slots[i].ratio : 0;
        ctx.fillStyle = '#0a1219';
        ctx.fillRect(x, y, bw, 7);
        ctx.fillStyle = i === (tb ? tb.writeIndex : 0) ? Ch.C.cyan : '#1d4e5c';
        ctx.fillRect(x, y + 7 * (1 - r), bw, 7 * r);
        ctx.strokeStyle = i === (tb ? tb.writeIndex : 0) ? '#3fb8cc' : '#16222c';
        ctx.lineWidth = 1;
        ctx.strokeRect(x + 0.5, y + 0.5, bw - 1, 7);
      }
    } else if (id === 'cat') {
      const ms = pc.concat_pending_ms;
      const frac = Math.min(1, ms / 40);         // OUTPUT_BUFFER_MAX_MS
      ctx.fillStyle = '#0a0a14';
      ctx.fillRect(p.x + 10, p.y + p.h + 5, p.w - 20, 5);
      ctx.fillStyle = Ch.C.violet;
      ctx.fillRect(p.x + 10, p.y + p.h + 5, (p.w - 20) * frac, 5);
      ctx.fillStyle = Ch.C.text;
      ctx.font = '8px ui-monospace, monospace';
      ctx.textAlign = 'center';
      ctx.fillText(pc.concat_packets + ' paq. concatenados', p.x + p.w / 2, p.y + p.h + 18);
    } else if (id === 'res') {
      const v = pc.speed_ppm / 1000;
      const cx = p.x + p.w / 2;
      const cy = p.y + p.h + 9;
      ctx.strokeStyle = '#1e2836';
      ctx.lineWidth = 3;
      ctx.beginPath(); ctx.moveTo(cx - 26, cy); ctx.lineTo(cx + 26, cy); ctx.stroke();
      ctx.fillStyle = '#1e2836';
      ctx.fillRect(cx - 0.5, cy - 5, 1, 5);
      ctx.fillStyle = Ch.C.violet;
      ctx.beginPath();
      ctx.arc(cx + Math.max(-26, Math.min(26, v * 26)), cy, 3, 0, Math.PI * 2);
      ctx.fill();
      ctx.font = '8px ui-monospace, monospace';
      ctx.fillStyle = Ch.C.text;
      ctx.textAlign = 'left';
      ctx.fillText(pc.speed_ppm + ' ppm', cx + 32, cy);
      ctx.textAlign = 'center';
    } else if (id === 'plc') {
      ctx.fillStyle = pc.concealed_ms > 0 ? '#b06c9a' : '#2a2030';
      ctx.fillRect(p.x + 8, p.y + p.h + 5, p.w - 16, 3);
      if (pc.underruns > 0) {
        ctx.fillStyle = '#b06c9a';
        ctx.fillRect(p.x + 8, p.y + p.h + 5, p.w - 16, 3);
      }
    } else if (id === 'sock') {
      ctx.fillStyle = Ch.C.text;
      ctx.font = '8.5px ui-monospace, monospace';
      ctx.textAlign = 'center';
      ctx.fillText(stats.snd.sends + ' enviados · ' + stats.snd.sends_redund, p.x + p.w / 2, p.y + p.h + 9);
    } else if (id === 'dev') {
      ctx.fillStyle = Ch.C.text;
      ctx.font = '8.5px ui-monospace, monospace';
      ctx.textAlign = 'center';
      ctx.fillText(pc.latency_buffer_ms + ' ms en búferes', p.x + p.w / 2, p.y + p.h + 9);
    }
    void sim;
  }

  function isActive(n, sim, stats) {
    if (!sim.enabled) return false;
    switch (n.id) {
      case 'chunk': case 'tbuf': case 'codec': case 'crypt': case 'sock':
        return sim.engine.chunksEmitted > 0;
      case 'jbuf': case 'plc': case 'dec': case 'res': case 'cat': case 'dev':
        return stats.pc.started === undefined ? true : stats.pc.buffer >= 0;
      default: return sim.engine.chunksEmitted > 0;
    }
  }

  function isHot(n, stats) {
    const pc = stats.pc;
    if (n.id === 'plc') return pc.underruns > 0 || pc.concealed_ms > 0;
    if (n.id === 'sock') return stats.snd.duplicating;
    if (n.id === 'jbuf') return pc.buffer > pc.jitter_fill + 2;
    if (n.id === 'cat') return pc.concat_pending_ms > 35;   // a punto del tope de 40 ms
    return false;
  }

  /* ---------------------------------------------------------- paquetes */
  function drawPackets(ctx, sim, stats, w, h, sock) {
    const y = sock.y + 21;
    const x0 = NET_X0 * w;
    const x1 = NET_X1 * w;
    const now = sim.simMs;
    const bw = Math.max(60, x1 - x0);

    for (const p of sim.packets) {
      const total = Math.max(0.5, p.t1 - p.t0);
      const prog = (now - p.t0) / total;

      if (p.lost) {
        // se desvanece y cae en el centro del cable
        const k = Math.min(1, Math.max(0, prog));
        const px = x0 + bw * 0.35 + k * bw * 0.3;
        const py = y + Math.sin(k * Math.PI) * 26;
        ctx.globalAlpha = 1 - k;
        ctx.strokeStyle = Ch.C.red;
        ctx.lineWidth = 1.8;
        ctx.beginPath();
        ctx.moveTo(px - 4, py - 4); ctx.lineTo(px + 4, py + 4);
        ctx.moveTo(px + 4, py - 4); ctx.lineTo(px - 4, py + 4);
        ctx.stroke();
        ctx.globalAlpha = 1;
        continue;
      }
      if (prog > 1) continue;
      if (prog < -0.05) continue;

      const px = x0 + bw * prog;
      const jitterY = ((p.seq * 2654435761) % 1000) / 1000 * 30 - 15;
      const py = y + jitterY;

      ctx.save();
      ctx.shadowBlur = 8;
      ctx.shadowColor = p.redundant ? 'rgba(167,139,250,0.8)' : 'rgba(53,214,230,0.85)';
      ctx.fillStyle = p.redundant ? Ch.C.violet : Ch.C.cyan;
      ctx.globalAlpha = p.redundant ? 0.8 : 1;
      ctx.beginPath();
      ctx.arc(px, py, p.redundant ? 2.6 : 3.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();

      if (p.redundant) {
        ctx.strokeStyle = 'rgba(167,139,250,0.55)';
        ctx.lineWidth = 1;
        ctx.beginPath(); ctx.arc(px, py, 5.5, 0, Math.PI * 2); ctx.stroke();
      }
    }
    void stats;
  }

  /* --------------------------------------------------------- feedback */
  function drawFeedback(ctx, byId, sim, stats, w, h) {
    const a = byId.dev;
    const b = byId.fb;
    const yMid = h - 22;
    ctx.save();
    ctx.strokeStyle = '#2f4a3a';
    ctx.lineWidth = 1.2;
    ctx.setLineDash([5, 4]);
    ctx.beginPath();
    ctx.moveTo(b.x + b.w / 2, b.y + b.h);
    ctx.lineTo(b.x + b.w / 2, yMid);
    ctx.lineTo(a.x + a.w / 2, yMid);
    ctx.lineTo(a.x + a.w / 2, a.y + a.h);
    ctx.stroke();
    ctx.restore();

    ctx.fillStyle = '#4ade80';
    ctx.font = '600 9.5px ui-monospace, monospace';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'bottom';
    ctx.fillText('feedback  MSFB · 12 B · 1 Hz · sin cifrar', (b.x + a.x + a.w + b.w) / 2, yMid - 5);

    // puntos viajando en sentido contrario
    const now = sim.simMs;
    for (let i = sim.feedbackInFlight.length - 1; i >= 0; i--) {
      const fb = sim.feedbackInFlight[i];
      const total = Math.max(1, fb.arrival - now + (fb.oneWay || 10));
      const k = 1 - Math.max(0, Math.min(1, (fb.arrival - now) / (fb.oneWay || 10)));
      void total;
      if (k < 0 || k > 1) continue;
      const seg = k < 0.5 ? k * 2 : (1 - k) * 2;
      let px, py;
      if (k < 0.5) {
        px = b.x + b.w / 2;
        py = b.y + b.h + (yMid - b.y - b.h) * seg;
      } else {
        px = b.x + b.w / 2 + (a.x + a.w / 2 - b.x - b.w / 2) * seg;
        py = yMid + (a.y + a.h - yMid) * seg;
      }
      ctx.fillStyle = '#4ade80';
      ctx.beginPath();
      ctx.arc(px, py, 3, 0, Math.PI * 2);
      ctx.fill();
    }

    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = Ch.C.text;
    ctx.font = '9px ui-monospace, monospace';
    ctx.fillText('loss_bp ' + stats.pc.loss_bp, b.x + b.w / 2 + 8, yMid);
    void w;
  }

  MS.Topology = { draw, NODES };
})(typeof window !== 'undefined' ? window : globalThis);