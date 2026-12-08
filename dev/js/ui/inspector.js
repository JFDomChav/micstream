/* =========================================================================
 * MicStream · dev/ui/inspector.js
 * Volcado hexadecimal del datagrama v2 con las brackets de los campos,
 * la cabecera como associated data y el desglose del tamaño en bytes.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const P = MS.Protocol;
  const Ch = MS.Charts;

  const FIELD_COLORS = ['#5aa9ff', '#5aa9ff', '#ffb340', '#35d6e6', '#a78bfa', '#a78bfa', '#ffb340', '#4ade80'];

  function renderHex(canvas, headEl, bytes, fields, tagStart) {
    const { ctx, w, h } = Ch.fit(canvas);
    ctx.fillStyle = '#070a0f';
    ctx.fillRect(0, 0, w, h);

    const perRow = 16;
    const rows = Math.ceil(bytes.length / perRow);
    const usable = w - 16;
    const cell = usable / perRow;
    const rowH = Math.min(20, (h - 28) / Math.max(rows, 1));
    const topPad = 22;                       // espacio para las brackets

    // regla de columnas
    let ruler = '      ';
    for (let i = 0; i < perRow; i++) ruler += (i % 8 === 0 && i !== 0 ? ' ' : '') + i.toString(16).padStart(2, '0');
    headEl.textContent = ruler;

    // color por byte
    const colorOf = new Array(bytes.length);
    for (let i = 0; i < bytes.length; i++) {
      if (i < tagStart) {
        const f = fields.find((x) => i >= x.off && i < x.off + x.size);
        colorOf[i] = f ? FIELD_COLORS[fields.indexOf(f) % FIELD_COLORS.length] : '#8b9bb0';
      } else if (i >= bytes.length - 16) {
        colorOf[i] = '#e07ad8';
      } else {
        colorOf[i] = '#4f7f8a';
      }
    }

    ctx.textBaseline = 'middle';
    for (let r = 0; r < rows; r++) {
      const y = topPad + r * rowH + rowH / 2;
      ctx.font = '10px ui-monospace, monospace';
      ctx.textAlign = 'left';
      ctx.fillStyle = '#3d4f68';
      ctx.fillText((r * perRow).toString(16).padStart(4, '0'), 4, y);

      ctx.font = '600 11px ui-monospace, monospace';
      for (let c = 0; c < perRow; c++) {
        const idx = r * perRow + c;
        if (idx >= bytes.length) break;
        const x = 40 + c * cell + cell / 2;
        ctx.fillStyle = colorOf[idx];
        ctx.fillText(bytes[idx].toString(16).padStart(2, '0'), x, y);
      }
    }

// brackets de campos sobre la primera fila
    const bY = 9;
    for (let fi = 0; fi < fields.length; fi++) {
      const f = fields[fi];
      if (f.off + f.size > perRow) continue;
      const x0 = 40 + f.off * cell;
      const x1 = 40 + (f.off + f.size) * cell - 3;
      ctx.strokeStyle = FIELD_COLORS[fi % FIELD_COLORS.length];
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(x0, bY + 4); ctx.lineTo(x0, bY); ctx.lineTo(x1, bY); ctx.lineTo(x1, bY + 4);
      ctx.stroke();
      ctx.fillStyle = FIELD_COLORS[fi % FIELD_COLORS.length];
      ctx.font = '9px ui-monospace, monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'bottom';
      ctx.fillText(f.name, (x0 + x1) / 2, bY - 1);
    }

    // zonas AAD / ciphertext / tag en el margen izquierdo
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.font = '9px ui-monospace, monospace';
    const zones = [
      [0, tagStart, '#5aa9ff', 'AAD'],
      [tagStart, bytes.length - 16, '#35d6e6', ''],
      [bytes.length - 16, bytes.length, '#e07ad8', 'tag'],
    ];
    for (const [a, b, col, lab] of zones) {
      if (b <= a) continue;
      const yA = topPad + Math.floor(a / perRow) * rowH + 2;
      const yB = topPad + Math.ceil(b / perRow) * rowH - 2;
      ctx.fillStyle = col + '55';
      ctx.fillRect(46, yA, 2, Math.max(3, yB - yA));
      if (lab) {
        ctx.fillStyle = col;
        ctx.fillText(lab, 2, (yA + yB) / 2);
      }
    }
  }

  function renderFields(el, pkt, presetName, dup) {
    if (!pkt) {
      el.innerHTML = '<div class="field"><span class="fname">—</span><span class="fval">aún sin paquetes</span></div>';
      return;
    }
    const b = pkt.packet;
    const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
    const hex = (n, len) => n.toString(16).toUpperCase().padStart(len, '0');
    const preset = P.PRESETS[presetName];

    const rows = [
      ['magic', '0x' + hex(b[0], 2) + "  ('M')", 'fijo — 0x4D'],
      ['version', String(b[1]), 'fijo — 2'],
      ['format', String(b[2]), b[2] === 0 ? '0 = PCM16' : '1 = Opus'],
      ['sample_rate', String(dv.getUint16(3, false)) + ' Hz', 'uint16 BE'],
      ['seq', String(dv.getUint32(5, false)), 'uint32 · +1 por paquete'],
      ['session', '0x' + hex(dv.getUint32(9, false), 8), 'uint32 aleatorio por arranque'],
      ['sent_ms', String(dv.getUint32(13, false) * 4294967296 + dv.getUint32(17, false)), 'uint64 · instante de captura'],
      ['fb_port', String(dv.getUint16(21, false)), 'uint16 · puerto de feedback'],
      ['payload', String(dv.getUint32(23, false) & 0xffffff ? '' : '') + pkt.payloadBytes + ' B',
        preset.format === P.FORMAT_OPUS ? 'frame Opus comprimido' : 'PCM16 mono'],
      ['ciphertext', (pkt.payloadBytes) + ' B', 'AES-256-GCM'],
      ['tag', '16 B', 'GCM 128 bits, siempre al final'],
      ['TOTAL', pkt.packetBytes + ' B', '23 + payload + 16'],
    ];
    if (dup) rows.splice(12, 0, ['estado', 'duplicado', 'descartado por seq repetido']);

    el.innerHTML = rows.map(([k, v, n]) =>
      '<div class="field"><span class="fname">' + k + '</span>' +
      '<span class="fval">' + v + '<span class="fnote">' + n + '</span></span></div>'
    ).join('');
  }

  function renderNonce(aEl, bEl, fullEl, pkt) {
    if (!pkt) { aEl.textContent = bEl.textContent = fullEl.textContent = '—'; return; }
    const dv = new DataView(pkt.packet.buffer, pkt.packet.byteOffset, pkt.packet.byteLength);
    const session = dv.getUint32(9, false);
    const seq = dv.getUint32(5, false);
    aEl.textContent = '0x' + session.toString(16).toUpperCase().padStart(8, '0');
    bEl.textContent = '0x' + seq.toString(16).toUpperCase().padStart(8, '0');
    fullEl.textContent = MS.Crypto.hex(MS.Crypto.deriveNonceV2(session, seq)).toUpperCase()
      .replace(/(.{4})/g, '$1 ').trim();
  }

  function renderSize(barEl, legendEl, stats, presetName) {
    const p = P.PRESETS[presetName];
    const payload = stats.payloadBytes;
    const parts = [
      { label: 'cabecera v2', n: P.HEADER_V2_SIZE, color: '#5aa9ff', note: '23 B · también es el AAD' },
      { label: p.format === P.FORMAT_OPUS ? 'frame Opus' : 'PCM16', n: payload, color: '#35d6e6',
        note: p.format === P.FORMAT_OPUS ? 'a ~' + stats.kbps.toFixed(0) + ' kbit/s' : 'rate × channels × 2 × chunkMs' },
      { label: 'tag GCM', n: P.TAG_SIZE, color: '#e07ad8', note: '128 bits, autenticación' },
    ];
    const total = parts.reduce((a, b) => a + b.n, 0);
    barEl.innerHTML = parts.map((s) =>
      '<div style="flex:' + s.n + ';background:' + s.color + '" title="' + s.label + '">' +
      (s.n / total > 0.12 ? s.n + ' B' : '') + '</div>'
    ).join('');
    legendEl.innerHTML = parts.map((s) =>
      '<div><i style="background:' + s.color + '"></i>' + s.label +
      '<span style="color:#5b6a7d;font-size:10.5px"> — ' + s.note + '</span>' +
      '<b>' + s.n + ' B</b></div>'
    ).join('') +
      '<div style="margin-top:4px;border-top:1px solid #1e2836;padding-top:5px">' +
      '<i style="background:#3d4f68"></i>Datagrama completo<b>' + total + ' B</b></div>';
  }

  MS.Inspector = { renderHex, renderFields, renderNonce, renderSize };
})(typeof window !== 'undefined' ? window : globalThis);