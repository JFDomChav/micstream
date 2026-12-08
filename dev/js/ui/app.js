/* =========================================================================
 * MicStream · dev/ui/app.js
 * Arranque, bucle de animación, controles y actualización de paneles.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const P = MS.Protocol;
  const Ch = MS.Charts;
  const Net = MS.Network;

  const $ = (id) => document.getElementById(id);
  const fmt = (v, d = 1) => Number(v).toLocaleString('es-ES', { minimumFractionDigits: d, maximumFractionDigits: d });
  const now = () => performance.now();

  let sim = null;
  let running = false;
  let speed = 1;
  let lastFrame = 0;
  let acc = 0;
  let activeTab = 'packet';

  // series temporales
  const CAP = 420;
  const S = {
    jitter: new Ch.Series(CAP), fill: new Ch.Series(CAP), ewma: new Ch.Series(CAP),
    ppm: new Ch.Series(CAP), recvPpm: new Ch.Series(CAP),
    recvRate: new Ch.Series(CAP), nominal: new Ch.Series(CAP),
    netDelay: new Ch.Series(CAP), cola: new Ch.Series(CAP), buf: new Ch.Series(CAP),
    under: new Ch.Series(CAP), loss: new Ch.Series(CAP),
  };
  const spectroHistory = [];
  const FFT = 1024;
  let lastSample = 0;

  /* ================================================================= */
  /* Arranque                                                          */
  /* ================================================================= */
  function boot() {
    sim = new MS.Simulation({ preset: 'opus', outputRate: 48000, password: 'micstream' });
    sim.signal.setKind('voz');
    sim.net.applyProfile('wifi5');
    buildNetworkProfiles();
    bindControls();
    bindTabs();
    bindKeys();
    wirePreview();
    onPresetChange('opus');
    syncNetSliders();
    resetAll();
    requestAnimationFrame(loop);
  }

  function resetAll() {
    for (const k in S) S[k] = new Ch.Series(CAP);
    spectroHistory.length = 0;
    lastSample = 0;
    sim.reset();
    sim.applyOpts();
    sim.opts.plc = $('swPlc').checked;
    sim.opts.drift = $('swDrift').checked;
    sim.opts.trim = $('swTrim').checked;
    sim.opts.feedback = $('swFeedback').checked;
    sim.opts.netEnabled = $('swNet').checked;
    sim.opts.senderPpm = +$('driftRange').value;
    sim.opts.captureStalls = +$('stallRange').value;
  }

  /* ================================================================= */
  /* Controles                                                         */
  /* ================================================================= */
  function buildNetworkProfiles() {
    const sel = $('profileSel');
    sel.innerHTML = Object.keys(Net.PROFILES).map((k) =>
      '<option value="' + k + '">' + Net.PROFILES[k].label + '</option>'
    ).join('');
    sel.value = 'wifi5';
    sel.addEventListener('change', () => {
      sim.net.applyProfile(sel.value);
      syncNetSliders();
    });
  }

  function syncNetSliders() {
    $('latRange').value = sim.net.base;
    $('jitRange').value = sim.net.jitter;
    $('lossRange').value = (sim.net.loss * 100).toFixed(1);
    $('reoRange').value = (sim.net.reorder * 100).toFixed(1);
    $('latOut').textContent = Math.round(sim.net.base);
    $('jitOut').textContent = Math.round(sim.net.jitter);
    $('lossOut').textContent = (sim.net.loss * 100).toFixed(1).replace('.', ',');
    $('reoOut').textContent = (sim.net.reorder * 100).toFixed(1).replace('.', ',');
  }

  function bindControls() {
    $('btnPlay').addEventListener('click', () => setRunning(!running));
    $('btnReset').addEventListener('click', () => { resetAll(); if (!running) setRunning(true); });

    $('speedSeg').addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      [...$('speedSeg').children].forEach((x) => x.classList.toggle('on', x === b));
      speed = +b.dataset.speed;
    });

    $('presetSeg').addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      [...$('presetSeg').children].forEach((x) => x.classList.toggle('on', x === b));
      onPresetChange(b.dataset.preset);
    });

    $('signalSel').addEventListener('change', (e) => sim.signal.setKind(e.target.value));

    $('driftRange').addEventListener('input', (e) => {
      const v = +e.target.value;
      $('driftOut').textContent = (v > 0 ? '+' : '') + v + ' ppm';
      sim.opts.senderPpm = v;
    });

    $('stallRange').addEventListener('input', (e) => {
      const v = +e.target.value;
      $('stallOut').textContent = v + ' %';
      // v = % de prob de entrar en parón; cada parón dura 40–400 ms
      sim.opts.captureStalls = v;
    });

    for (const [id, out] of [['latRange', 'latOut'], ['jitRange', 'jitOut'], ['lossRange', 'lossOut'], ['reoRange', 'reoOut']]) {
      $(id).addEventListener('input', (e) => {
        const v = +e.target.value;
        $(out).textContent = id === 'latRange' || id === 'jitRange' ? Math.round(v) : v.toFixed(1).replace('.', ',');
        sim.net.profile = 'custom';
        if (id === 'latRange') sim.net.base = v;
        if (id === 'jitRange') sim.net.jitter = v;
        if (id === 'lossRange') sim.net.loss = v / 100;
        if (id === 'reoRange') sim.net.reorder = v / 100;
      });
    }

    const sw = { swFeedback: 'feedback', swPlc: 'plc', swDrift: 'drift', swTrim: 'trim', swNet: 'netEnabled' };
    for (const id in sw) {
      $(id).addEventListener('change', (e) => {
        sim.opts[sw[id]] = e.target.checked;
        sim.applyOpts();
      });
    }

    $('outRateSel').addEventListener('change', (e) => {
      const keepRunning = running;
      setRunning(false);
      sim.outputRate = +e.target.value;
      resetAll();
      setRunning(keepRunning);
    });

    $('btnSelftest').addEventListener('click', runSelfTest);
  }

  function onPresetChange(name) {
    const keepRunning = running;
    setRunning(false);
    const p = P.PRESETS[name];
    const frames = name === 'opus' ? p.frameMs : p.chunkMs;
    const pkt = name === 'opus' ? 359 : P.packetSize(name, P.chunkBytes(p));
    const kbps = (pkt * 8 * (1000 / frames)) / 1000;
    const runs = 3 * frames;
    $('presetHint').innerHTML =
      '<b>' + fmt(p.rate, 0) + ' Hz · ' + p.chunkMs + ' ms</b> → la captura entra en el búfer ' +
      'triple (3 ranuras de ' + frames + ' ms; vuelta completa cada ' + runs + ' ms). ' +
      (name === 'opus'
        ? 'Dos chunks de 10 ms llenan cada frame Opus de 1920 B que se guarda en la ranura.'
        : 'Cada chunk de ' + P.chunkBytes(p) + ' B llena una ranura.') +
      ' Al llenarse, la ranura se convierte en el paquete: <b>' + (1000 / frames) +
      ' paq/s</b>. Datagrama ≈ <b>' + pkt + ' B</b> ⇒ <b>' + fmt(kbps, 0) + ' kbit/s</b>.';

    sim.setPreset(name);
    sim.signal.setKind($('signalSel').value);
    sim.applyOpts();
    for (const k in S) S[k] = new Ch.Series(CAP);
    spectroHistory.length = 0;
    lastSample = 0;
    setRunning(keepRunning);
  }

  function bindTabs() {
    $('tabs').addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      [...$('tabs').children].forEach((x) => x.classList.toggle('on', x === b));
      activeTab = b.dataset.tab;
      document.querySelectorAll('.tabpane').forEach((p) =>
        p.classList.toggle('on', p.dataset.pane === activeTab));
      render(true);
    });
  }

  function bindKeys() {
    root.addEventListener('keydown', (e) => {
      if (e.target.matches('input,select,textarea')) return;
      if (e.code === 'Space') { e.preventDefault(); setRunning(!running); }
      if (e.code === 'KeyR') resetAll();
    });
  }

  function setRunning(v) {
    running = v;
    sim.enabled = v;
    $('playIcon').textContent = v ? '❚❚' : '▶';
    $('playLabel').textContent = v ? 'Pausa' : 'Iniciar';
    lastFrame = now();
    acc = 0;
  }

  function runSelfTest() {
    const el = $('selftestOut');
    el.innerHTML = '<div class="t"><span class="m">…</span><span class="d">derivando PBKDF2 (100 000 iteraciones) y verificando vectores…</span></div>';
    setTimeout(() => {
      const t0 = now();
      const res = MS.Crypto.selfTest();
      const dt = now() - t0;
      const okAll = res.every((r) => r.ok);
      el.innerHTML = res.map((r) =>
        '<div class="t ' + (r.ok ? 'ok' : 'bad') + '"><span class="m">' + (r.ok ? '✓' : '✗') + '</span>' +
        '<span class="d">' + r.name + '<br>' + r.got + '</span></div>'
      ).join('') +
      '<div class="t ' + (okAll ? 'ok' : 'bad') + '"><span class="m">' + (okAll ? '=' : '!') + '</span>' +
      '<span class="d">' + (okAll ? 'Todo correcto' : 'HAY FALLOS') + ' · ' + dt.toFixed(0) + ' ms</span></div>';
    }, 30);
  }

  /* ================================================================= */
  /* Bucle                                                             */
  /* ================================================================= */
  function loop(t) {
    requestAnimationFrame(loop);
    const dtReal = Math.min(80, t - lastFrame);
    lastFrame = t;

    if (running && dtReal > 0) {
      acc += dtReal * speed;
      const stepMs = 1000 / 120;
      let guard = 0;
      while (acc >= stepMs && guard++ < 400) {
        acc -= stepMs;
        sim.step(stepMs);
      }
    }

    sample();
    render(false);
  }

  function sample() {
    const st = sim.getStats();
    const t = sim.simMs;
    if (t - lastSample < 60 && t !== 0) return;
    lastSample = t;

    const pc = st.pc;
    S.jitter.push(t, pc.buffer);
    S.fill.push(t, pc.jitter_fill);
    S.ewma.push(t, sim.pipeline.ewmaSize === null ? NaN : sim.pipeline.ewmaSize);
    S.ppm.push(t, pc.speed_ppm);
    S.recvPpm.push(t, Math.max(-2000, Math.min(2000, pc.recv_ppm)));
    S.recvRate.push(t, pc.recv_rate);
    S.nominal.push(t, 1000 / (sim.preset.format === P.FORMAT_OPUS ? sim.preset.frameMs : sim.preset.chunkMs));
    S.netDelay.push(t, st.net.mean);
    S.cola.push(t, pc.latency_cola_ms);
    S.buf.push(t, pc.latency_buffer_ms);
    S.under.push(t, pc.underruns);
    S.loss.push(t, st.net.lossPct);
  }

  /* ================================================================= */
  /* Render                                                            */
  /* ================================================================= */
  function render(force) {
    const st = sim.getStats();
    renderTop(st);
    renderMetrics(st);
    if (activeTab === 'packet') renderPacket(st);
    else if (activeTab === 'buffers') renderBuffers(st);
    else if (activeTab === 'buffer') renderBuffer(st);
    else if (activeTab === 'drift') renderDrift(st);
    else if (activeTab === 'latency') renderLatency(st);
    else if (activeTab === 'audio') renderAudio();
    else if (activeTab === 'log') renderLog();
    MS.Topology.draw($('topoCanvas'), sim, st);
    void force;
  }

  function renderTop(st) {
    $('tClock').textContent = fmt(st.simMs / 1000, 1) + ' s';
    $('tPps').textContent = fmt(st.pps, 1);
    $('tKbps').textContent = fmt(st.kbps, 1);
    // Tamaño real del último datagrama; en Opus varía con el contenido.
    $('tPkt').textContent = st.packetBytes + ' B';
    $('tPkt').title = st.preset === 'opus'
      ? '39 B de sobre + frame Opus modelado (varía con la señal)'
      : '23 B de cabecera + ' + st.payloadBytes + ' B de payload + 16 B de tag';
  }

  function renderMetrics(st) {
    const pc = st.pc;
    $('mJitter').textContent = String(pc.buffer);
    $('mJitterSub').textContent = pc.jitter_audio_ms.toFixed(0) + ' ms de audio';
    $('mFill').textContent = String(pc.jitter_fill);
    $('mLoss').textContent = fmt(pc.loss_bp / 100, 2) + ' %';
    $('mLossSub').textContent = pc.loss_bp + ' bp · red ' + fmt(st.net.lossPct, 2) + ' %';
    $('mPpm').textContent = (pc.speed_ppm > 0 ? '+' : '') + pc.speed_ppm;

    $('mNet').textContent = fmt(st.net.mean, 1);
    $('mBuf').textContent = String(pc.latency_buffer_ms);
    $('mCola').textContent = String(pc.latency_cola_ms);
    $('mE2e').textContent = fmt(st.net.mean + pc.latency_buffer_ms + pc.latency_cola_ms, 0);

    $('cRecv').textContent = pc.received;
    $('cCat').textContent = pc.concat_packets + ' · ' + pc.concat_ms + ' ms';
    const u = $('cUnder');
    u.textContent = pc.underruns + (pc.underruns_idle ? ' + ' + pc.underruns_idle + ' (inactivo)' : '');
    u.className = pc.underruns > 0 ? 'warn hot' : '';
    $('cConc').textContent = pc.concealed_ms + ' ms';
    $('cDup').textContent = pc.duplicates;
    $('cDrop').textContent = pc.dropped + ' evic. + ' + pc.jitter_dropped + ' tardíos + red ' + st.net.lost;
    const a = $('cAuth');
    a.textContent = pc.auth_errors;
    a.className = pc.auth_errors > 0 ? 'warn hot' : '';
    $('cResync').textContent = pc.resyncs;
    $('cSplice').textContent = pc.splices + ' / ' + pc.dup_silences;
    $('cReset').textContent = pc.latency_resets;

    $('cSession').textContent = '0x' + st.sender.session.toString(16).toUpperCase().padStart(8, '0');
    $('cFbPort').textContent = st.sender.fbPort;
    $('cSent').textContent = st.snd.sends;
    const tb = st.sender.triple;
    $('cTriple').textContent = 'ranura ' + (tb.writeIndex + 1) + ' · ' + fmt(tb.pendingMs, 1) + ' ms · ' +
      tb.slots.map((s) => Math.round(s.ratio * 100)).join('/') + ' %';
    $('cRed').textContent = st.snd.sends_redund + ' (' + fmt(st.snd.redundant_pct, 0) + ' %)';
    $('cSendMs').textContent = fmt(st.snd.send_avg_ms * 1000, 1) + ' µs';
    $('cFb').textContent = st.snd.fb_recv;
    $('cFbInt').textContent = st.snd.fb_interval_ms ? fmt(st.snd.fb_interval_ms, 0) + ' ms' : '—';
    $('cRtt').textContent = st.snd.fb_recv ? fmt(st.snd.fb_rtt_avg_ms, 1) + ' ms' : '—';
    const d = $('cDuping');
    d.textContent = st.snd.duplicating ? 'SÍ (≥ 2,00 %)' : 'no';
    d.className = st.snd.duplicating ? 'warn hot' : '';
  }

  /* --------------------------------------------------------- paquete */
  function renderPacket(st) {
    const list = sim.packets;
    const pkt = list.length ? list[list.length - 1] : null;
    if (!pkt || !pkt.packet) {
      $('hexCanvas').getContext('2d');
      MS.Inspector.renderFields($('packetFields'), null, sim.presetName, false);
      MS.Inspector.renderNonce($('nonceA'), $('nonceB'), $('nonceFull'), null);
      MS.Inspector.renderSize($('sizeBreak'), $('sizeLegend'), st, sim.presetName);
      return;
    }
    MS.Inspector.renderHex($('hexCanvas'), $('hexHead'), pkt.packet, P.V2_FIELDS, P.HEADER_V2_SIZE);
    MS.Inspector.renderFields($('packetFields'), pkt, sim.presetName, false);
    MS.Inspector.renderNonce($('nonceA'), $('nonceB'), $('nonceFull'), pkt);
    MS.Inspector.renderSize($('sizeBreak'), $('sizeLegend'), st, sim.presetName);
  }

  /* ------------------------------------------- búfer triple + ensamblado */
  function renderBuffers(st) {
    const tb = st.sender.triple;
    const pc = st.pc;
    Ch.triplePlot($('tbufCanvas'), {
      slots: tb.slots,
      capacity: tb.capacity,
      rate: tb.rate,
      writeIndex: tb.writeIndex,
      seals: tb.seals,
      wraps: tb.wraps,
      concat: pc.concat_log,
      concatText: pc.concat_ms,
      concatPending: pc.concat_pending_ms,
    });

    const last = tb.sealLog.length ? tb.sealLog[tb.sealLog.length - 1] : null;
    $('tbufStats').innerHTML = stat([
      ['ranuras', '3 × ' + fmt(tb.capacity, 0) + ' muestras = ' + fmt((tb.capacity / tb.rate) * 1000, 1) + ' ms cada una'],
      ['grabando en', 'ranura ' + (tb.writeIndex + 1) + ' · ' + fmt(tb.pendingMs, 2) + ' ms acumulados'],
      ['llenadas', tb.slots.map((s, i) =>
        (i + 1) + ': ' + fmt(s.ms, 1) + ' ms').join(' · ')],
      ['paquetes cerrados', tb.seals + ' (' + tb.wraps + ' vueltas 1→2→3→1)'],
      ['último paquete', last
        ? 'ranura ' + (last.slot + 1) + ' · ' + fmt((last.samples / tb.rate) * 1000, 1) + ' ms de audio'
        : '—'],
      ['receptor · concatenados', pc.concat_packets + ' paq. · ' + pc.concat_ms + ' ms'],
      ['receptor · esperando', pc.concat_pending_ms + ' ms (tope 40 ms)'],
      ['huecos rellenados', pc.concealed_ms + ' ms de PLC'],
    ]);
  }

  /* --------------------------------------------------- jitter buffer */
  function renderBuffer(st) {
    const pc = st.pc;
    const cols = 110;
    const lastServed = pc.lastServed || 0;
    const first = Math.max(0, lastServed - cols + 10);
    const servedSet = new Set(pc.recent_served || []);
    const buffered = new Set(pc.buffer_items || []);
    const lost = st.lostSeqs || new Set();
    const duped = st.dupeSeqs || new Set();
    const delivered = st.deliveredSeqs || new Set();
    const concealed = new Map(pc.conceal_seq || []);

    const COLOR = {
      pending: { color: '#1d4e5c', border: '#3fb8cc', textColor: '#bdf0f8' },
      served: { color: '#0c1a22', border: '#1b2b36', textColor: '#3f6675' },
      lost: { color: '#7a1f2b', border: '#ff5d6c', textColor: '#ffc4ca' },
      empty: { color: '#080b10', border: '#111820' },
    };

    const rows = [];
    for (let i = 0; i < cols; i++) {
      const s = first + i;
      // Se marca como perdido si la red lo descartó o si nunca llegó al
      // jitter buffer antes de ser servido.
      const neverDelivered = s < lastServed && !delivered.has(s);
      const stt = buffered.has(s) ? 'pending'
        : (lost.has(s) || neverDelivered) ? 'lost'
        : servedSet.has(s) ? 'served' : 'empty';
      rows.push(Object.assign(
        { row: 0, label: (i % 10 === 0 ? String(s) : ''), dup: duped.has(s) },
        COLOR[stt]
      ));
      const n = concealed.get(s);
      rows.push({
        row: 1,
        color: n ? '#5a2f47' : '#080b10',
        border: n ? '#d08ab8' : '#111820',
        textColor: n ? '#ffd7ee' : undefined,
        label: n ? String(Math.round((n / (pc.output_rate_hint || 48000)) * 1000)) : '',
      });
    }

    Ch.jitterPlot($('bufferCanvas'), rows, {
      cols,
      title: 'paquetes por número de secuencia',
      note: 'izquierda = más antiguo',
      firstSeq: first,
      fill: pc.jitter_fill,
      fillSeq: lastServed + pc.jitter_fill,
      windowMs: cols * (sim.preset.format === P.FORMAT_OPUS ? 20 : sim.preset.chunkMs),
    });

    $('bufferStats').innerHTML = stat([
      ['capacidad', '64 paquetes'],
      ['relleno actual', pc.buffer + ' paq. = ' + pc.jitter_audio_ms.toFixed(0) + ' ms'],
      ['objetivo adaptativo', pc.jitter_fill + ' (3 → 5)'],
      ['tope por tiempo', '1000 ms'],
      ['recibidos únicos', pc.received_unique],
      ['huecos detectados', pc.missing],
      ['duplicados rechazados', pc.duplicates],
      ['tardíos (seq ya servido)', pc.jitter_dropped],
      ['descartados (evic./obsoletos)', pc.dropped],
      ['copias redundantes rechazadas', st.dupeSeqs ? st.dupeSeqs.size : 0],
      ['pérdida estimada', pc.loss_bp + ' bp'],
      ['último seq servido', String(lastServed)],
    ]);
  }

  function stat(pairs) {
    return pairs.map(([k, v]) => k + ': <b>' + v + '</b>').join(' &nbsp;·&nbsp; ');
  }

  /* ------------------------------------------------------------ deriva */
  function renderDrift(st) {
    const t = sim.simMs;
    Ch.timePlot($('driftCanvas'), [
      Object.assign(S.ppm, { color: Ch.C.violet, label: 'ppm aplicados', width: 1.8 }),
      Object.assign(S.recvPpm, { color: Ch.C.amber, label: 'deriva por tasa (diagnóstico)', dash: [3, 3], width: 1.2 }),
    ], {
      tNow: t, autoY: true, fmtY: (v) => (Math.abs(v) >= 1000 ? (v / 1000).toFixed(1) + 'k' : v.toFixed(0)),
      bands: [{ from: -MS.Receiver.DEFAULTS.MAX_SPEED_PPM, to: MS.Receiver.DEFAULTS.MAX_SPEED_PPM, color: 'rgba(167,139,250,0.05)' }],
      lines: [
        { y: 0, color: '#3d4f68' },
        { y: 1000, color: 'rgba(255,179,64,0.45)', dash: [2, 4], label: '+1000 ppm (tope)' },
        { y: -1000, color: 'rgba(255,179,64,0.45)', dash: [2, 4], label: '−1000 ppm (tope)' },
      ],
    });

    Ch.timePlot($('driftLevelCanvas'), [
      Object.assign(S.jitter, { color: Ch.C.cyan, label: 'paquetes en el búfer', width: 1.8 }),
      Object.assign(S.fill, { color: Ch.C.amber, label: 'relleno objetivo (adaptativo)', dash: [4, 3] }),
      Object.assign(S.ewma, { color: Ch.C.violet, label: 'media móvil (α = 0,15)', width: 1.3 }),
    ], {
      tNow: t, autoY: true, yFloor: 0, fmtY: (v) => v.toFixed(1),
      lines: [{ y: 0, color: '#3d4f68' }],
    });

    const lt = sim.pipeline.lastTune || {};
    $('driftStats').innerHTML = stat([
      ['deriva inyectada', (sim.opts.senderPpm > 0 ? '+' : '') + sim.opts.senderPpm + ' ppm'],
      ['último ajuste', lt.t ? (lt.t / 1000).toFixed(1) + ' s' : '—'],
      ['error de nivel', lt.error !== undefined ? lt.error.toFixed(2) + ' paq.' : '—'],
      ['tras zona muerta', lt.e !== undefined ? lt.e.toFixed(2) : '—'],
      ['término proporcional', lt.pTerm !== undefined ? lt.pTerm.toFixed(0) + ' ppm' : '—'],
      ['integrador', lt.pPpm !== undefined ? lt.pPpm.toFixed(0) + ' ppm' : '—'],
      ['tasa recibida', lt.recvRate !== undefined ? fmt(lt.recvRate, 1) + ' paq/s' : '—'],
      ['ppm en el remuestreador', sim.pipeline.resamplerSpeed === null || sim.pipeline.resamplerSpeed === undefined
        ? '—' : sim.pipeline.resamplerSpeed + ' ppm'],
    ]);
  }

  /* ---------------------------------------------------------- latencia */
  function renderLatency(st) {
    const pc = st.pc;
    const net = st.net.mean;
    const jit = pc.jitter_audio_ms;
    const out = pc.out_buf_ms;
    const cola = pc.latency_cola_ms;
    const enc = sim.preset.format === P.FORMAT_OPUS ? sim.preset.chunkMs : 0;
    const total = net + jit + out + cola + enc;

    const rows = [
      ['Captura + Opus', enc, '#a78bfa', 'MediaCodec agrupa 2 chunks de 10 ms'],
      ['Red · 1 sentido', net, '#5aa9ff', 'base ' + fmt(sim.net.base, 0) + ' ms + jitter σ ' + fmt(sim.net.jitter, 0) + ' ms'],
      ['Jitter buffer', jit, '#35d6e6', pc.buffer + ' paquetes · objetivo ' + pc.jitter_fill],
      ['Buffer de salida', out, '#4ade80', 'tope 40 ms (OUTPUT_BUFFER_MAX_MS)'],
      ['COLA', cola, '#ffb340', 'audio recibido y aún noPlaying en el reloj del emisor'],
    ];
    const maxT = Math.max(total * 1.25, 20);
    $('waterfall').innerHTML = rows.map(([k, v, c, n]) =>
      '<div class="wf-row"><span class="wf-label">' + k + '</span>' +
      '<span class="wf-bar"><span class="wf-fill" style="width:' + (v / maxT) * 100 + '%;background:' + c + '"></span></span>' +
      '<span class="wf-val">' + fmt(v, 1) + ' ms</span></div>'
    ).join('') +
      '<div class="wf-row total"><span class="wf-label">Total extremo a extremo</span>' +
      '<span class="wf-bar"><span class="wf-fill" style="width:' + (total / maxT) * 100 +
      '%;background:linear-gradient(90deg,#35d6e6,#a78bfa)"></span></span>' +
      '<span class="wf-val">' + fmt(total, 1) + ' ms</span></div>' +
      '<div class="hint" style="margin-top:4px">' + rows.map((r) => '<b>' + r[0] + '</b>: ' + r[3]).join(' · ') + '</div>';

    Ch.timePlot($('latencyCanvas'), [
      Object.assign(S.cola, { color: Ch.C.amber, label: 'COLA (ms)' }),
      Object.assign(S.buf, { color: Ch.C.cyan, label: 'jitter + salida (ms)' }),
      Object.assign(S.netDelay, { color: Ch.C.blue, label: 'red 1 sentido (ms)' }),
    ], {
      tNow: sim.simMs, autoY: true, yFloor: 0, fmtY: (v) => v.toFixed(0),
      lines: [{ y: 0, color: '#3d4f68' }],
    });

    $('latencyStats').innerHTML = stat([
      ['latencia medida (sent_ms)', pc.latency_last + ' ms'],
      ['mín / media / máx', pc.latency_min + ' / ' + pc.latency_avg + ' / ' + pc.latency_max + ' ms'],
      ['buffer (sin relojes)', pc.latency_buffer_ms + ' ms'],
      ['COLA (reloj del emisor)', pc.latency_cola_ms + ' ms'],
      ['tope del jitter', '1000 ms'],
      ['tope del buffer salida', '40 ms'],
    ]);
  }

  /* ------------------------------------------------------------- audio */
  function renderAudio() {
    const ring = sim.outputRing;
    let wave = sim.waveform;
    let mask = sim.concealMask;
    if (ring && ring.length) { wave = ring[ring.length - 1]; mask = sim.concealMask; }
    const marks = [];
    let m = 0;
    for (let i = 0; i < mask.length; i++) if (mask[i]) { m++; } else if (m) { marks.push({ start: i - m, samples: m }); m = 0; }
    if (m) marks.push({ start: mask.length - m, samples: m });

    Ch.waveform($('waveCanvas'), wave, sim.outputRate, marks);

    // Una columna del espectrograma cada ~60 ms
    if (running && wave.length >= FFT) {
      const spec = MS.DSP.spectrumDb(wave.subarray(wave.length - FFT), FFT);
      spectroHistory.push(spec);
      if (spectroHistory.length > 220) spectroHistory.shift();
    }
    Ch.spectrogram($('spectroCanvas'), spectroHistory, FFT, sim.outputRate);
    $('specLo').textContent = '40 Hz';
    $('specMid').textContent = fmt(sim.outputRate / 2 / 1000, 1) + ' kHz (Nyquist)';
    $('specHi').textContent = marks.length ? marks.length + ' tramo(s) de PLC en la ventana' : 'sin PLC en la ventana';
  }

  /* --------------------------------------------------------------- log */
  function renderLog() {
    const ev = sim.events.slice(-120).reverse();
    const cls = { conceal: 'conceal', dup: 'dup', warn: 'warn', error: 'error', info: 'info' };
    $('logView').innerHTML = ev.length
      ? ev.map((e) =>
        '<div class="' + (cls[e.kind] || '') + '">' +
        '<span class="lt">' + (e.t / 1000).toFixed(2) + ' s</span>' +
        '<span class="lk">' + e.kind.toUpperCase() + '</span>' +
        '<span class="ltx">' + e.text + '</span></div>'
      ).join('')
      : '<div><span class="lt">—</span><span class="lk">SIN EVENTOS</span><span class="ltx">aún no ha ocurrido nada reseñable</span></div>';
  }

  /* ================================================================= */
  /* Vista previa de la topología antes de arrancar                    */
  /* ================================================================= */
  function wirePreview() {
    $('topoLegend').innerHTML =
      ['<span><i style="background:#35d6e6"></i>paquete de audio</span>',
       '<span><i style="background:#a78bfa"></i>redundancia entre frames</span>',
       '<span><i style="background:#ff5d6c"></i>paquete perdido</span>',
       '<span><i style="background:#4ade80"></i>feedback MSFB</span>',
       '<span><i style="background:#ffb340"></i>nodo con actividad anómala</span>'].join('');
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();

  MS.App = { get sim() { return sim; } };
})(typeof window !== 'undefined' ? window : globalThis);