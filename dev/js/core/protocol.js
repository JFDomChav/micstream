/* =========================================================================
 * MicStream · dev/core/protocol.js
 * -------------------------------------------------------------------------
 * Espejo exacto de Android/Protocol.kt + PacketBuilder.kt y de
 * PC/mp_protocol.py. Todo big-endian.
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});
  const Crypto = MS.Crypto;

  const MAGIC_1 = 0x4d; // 'M'
  const MAGIC_2 = 0x50; // 'P'  (solo v1)
  const VERSION_2 = 2;
  const FORMAT_PCM16 = 0;
  const FORMAT_OPUS = 1;

  const HEADER_V2_SIZE = 23;
  const TAG_SIZE = 16;
  const MIN_PACKET_V2_SIZE = HEADER_V2_SIZE + TAG_SIZE; // 39
  const FEEDBACK_SIZE = 12;

  /** Presets: Protocol.kt:44-51 === mp_protocol.py:88-95 */
  const PRESETS = {
    voz: { rate: 16000, channels: 1, chunkMs: 20, format: FORMAT_PCM16, label: 'Voz' },
    musica: { rate: 44100, channels: 1, chunkMs: 5, format: FORMAT_PCM16, label: 'Música' },
    opus: {
      rate: 48000, channels: 1, chunkMs: 10, format: FORMAT_OPUS,
      bitRate: 128000, frameMs: 20, label: 'Opus',
    },
  };

  /** Description del layout v2 para el inspector de bytes. */
  const V2_FIELDS = [
    { off: 0, size: 1, name: 'magic', kind: 'const', note: "0x4D 'M'" },
    { off: 1, size: 1, name: 'version', kind: 'const', note: '2' },
    { off: 2, size: 1, name: 'format', kind: 'field', note: '0=PCM16, 1=Opus' },
    { off: 3, size: 2, name: 'sample_rate', kind: 'field', note: 'uint16 Hz' },
    { off: 5, size: 4, name: 'seq', kind: 'field', note: 'uint32, +1 por paquete' },
    { off: 9, size: 4, name: 'session', kind: 'field', note: 'uint32 aleatorio por arranque' },
    { off: 13, size: 8, name: 'sent_ms', kind: 'field', note: 'epoch ms, instante de captura' },
    { off: 21, size: 2, name: 'fb_port', kind: 'field', note: 'puerto UDP de feedback' },
  ];

  const FEEDBACK_FIELDS = [
    { off: 0, size: 4, name: 'magic', kind: 'const', note: '"MSFB"' },
    { off: 4, size: 4, name: 'loss_bp', kind: 'field', note: 'pérdida en puntos básicos (0..10000)' },
    { off: 8, size: 4, name: 'echo_seq', kind: 'field', note: 'seq del último audio recibido' },
  ];

  /** Bytes exactos del datagrama para un preset, formato y payload dados. */
  function packetSize(presetName, payloadBytes) {
    return HEADER_V2_SIZE + payloadBytes + TAG_SIZE;
  }

  /** Coste por segundo en la red, incluyendo cabecera y tag. */
  function bitrate(presetName, payloadBytes) {
    const p = PRESETS[presetName];
    const pkt = packetSize(presetName, payloadBytes);
    const pps = 1000 / p.chunkMs;
    return pkt * 8 * pps; // bits/s
  }

  // División entera, igual que Kotlin (`rate * chunkMs / 1000` con Int).
  function chunkSamples(preset) {
    return Math.floor((preset.rate * preset.chunkMs) / 1000);
  }
  function chunkBytes(preset) {
    return chunkSamples(preset) * 2;
  }
  /** Duración que un paquete ocupa en el jitter buffer (pipeline.py:434-446). */
  function packetAudioMs(presetName, payloadBytes) {
    const p = PRESETS[presetName];
    return p.format === FORMAT_OPUS ? 20.0 : (payloadBytes / (2.0 * p.rate)) * 1000.0;
  }

  /** Header v2 (23 B) — AAD de AES-GCM. */
  function buildHeaderV2(o) {
    const h = new Uint8Array(HEADER_V2_SIZE);
    const dv = new DataView(h.buffer);
    h[0] = MAGIC_1;
    h[1] = VERSION_2;
    h[2] = o.format & 0xff;
    dv.setUint16(3, o.sampleRate & 0xffff, false);
    dv.setUint32(5, o.seq >>> 0, false);
    dv.setUint32(9, o.session >>> 0, false);
    dv.setUint32(13, Math.floor(o.sentMs / 4294967296), false);
    dv.setUint32(17, o.sentMs >>> 0, false);
    dv.setUint16(21, o.fbPort & 0xffff, false);
    return h;
  }

  /** Header + ciphertext||tag. Devuelve el datagrama completo. */
  function buildPacketV2(key, o) {
    const header = buildHeaderV2(o);
    const nonce = Crypto.deriveNonceV2(o.session, o.seq);
    const body = Crypto.encrypt(key, nonce, o.payload, header);
    const pkt = new Uint8Array(header.length + body.length);
    pkt.set(header, 0);
    pkt.set(body, header.length);
    return { bytes: pkt, header, nonce, payloadBytes: o.payload.length };
  }

  function parsePacketV2(key, bytes) {
    if (bytes.length < MIN_PACKET_V2_SIZE) {
      throw new Error('paquete demasiado corto: ' + bytes.length + ' < ' + MIN_PACKET_V2_SIZE);
    }
    if (bytes[0] !== MAGIC_1) throw new Error('magic inválido');
    if (bytes[1] === MAGIC_2) throw new Error('formato v1 no soportado en la simulación');
    if (bytes[1] !== VERSION_2) throw new Error('versión inválida: ' + bytes[1]);
    const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const format = bytes[2];
    if (format !== FORMAT_PCM16 && format !== FORMAT_OPUS) {
      throw new Error('formato no soportado: ' + format);
    }
    const session = dv.getUint32(9, false);
    const seq = dv.getUint32(5, false);
    const nonce = Crypto.deriveNonceV2(session, seq);
    const aad = bytes.subarray(0, HEADER_V2_SIZE);
    const payload = Crypto.decrypt(key, nonce, bytes.subarray(HEADER_V2_SIZE), aad);
    return {
      format,
      sampleRate: dv.getUint16(3, false),
      seq,
      session,
      sentMs: dv.getUint32(13, false) * 4294967296 + dv.getUint32(17, false),
      fbPort: dv.getUint16(21, false),
      payload,
    };
  }

  function buildFeedback(lossBp, echoSeq) {
    const b = new Uint8Array(FEEDBACK_SIZE);
    b.set([0x4d, 0x53, 0x46, 0x42], 0); // "MSFB"
    const dv = new DataView(b.buffer);
    dv.setUint32(4, lossBp >>> 0, false);
    dv.setUint32(8, echoSeq >>> 0, false);
    return b;
  }

  function parseFeedback(bytes) {
    if (bytes.length < FEEDBACK_SIZE) return null;
    if (bytes[0] !== 0x4d || bytes[1] !== 0x53 || bytes[2] !== 0x46 || bytes[3] !== 0x42) return null;
    const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    return { lossBp: dv.getUint32(4, false), echoSeq: dv.getUint32(8, false) };
  }

  MS.Protocol = {
    MAGIC_1, MAGIC_2, VERSION_2,
    FORMAT_PCM16, FORMAT_OPUS,
    HEADER_V2_SIZE, TAG_SIZE, MIN_PACKET_V2_SIZE, NONCE_SIZE: 12, FEEDBACK_SIZE,
    V2_FIELDS, FEEDBACK_FIELDS,
    PRESETS,
    packetSize, bitrate, chunkSamples, chunkBytes, packetAudioMs,
    buildHeaderV2, buildPacketV2, parsePacketV2, buildFeedback, parseFeedback,
  };
})(typeof window !== 'undefined' ? window : globalThis);