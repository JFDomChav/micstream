/* =========================================================================
 * MicStream · dev/core/crypto.js
 * -------------------------------------------------------------------------
 * Puerto EXACTO y SINCRONO del cifrado del emisor/receptor:
 *
 *   Android/Crypto.kt        PBKDF2WithHmacSHA256, 100 000 iter, salt fijo
 *   Android/PacketBuilder.kt AES/GCM/NoPadding, tag 128 bits, header = AAD
 *   PC/mp_protocol.py        hashlib.pbkdf2_hmac + cryptography.AESGCM
 *
 * Todo es síncrono a propósito: la simulación avanza el reloj y construye
 * paquetes dentro del mismo tick, sin promesas pendientes que descuadren la
 * cadencia. Se implementa aquí AES-256-GCM completo (solo se necesita la
 * cifradora: GCM usa CTR para el cuerpo y GHASH para autenticar).
 *
 * `Crypto.selfTest()` valida contra el vector cross-language real generado
 * por PC/mp_protocol.build_packet_v2 (PacketBuilderTest.kt:94).
 * ====================================================================== */
(function (root) {
  'use strict';
  const MS = (root.MS = root.MS || {});

  /* --------------------------------------------------------------- SHA-256 */
  const K256 = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
    0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);

  function sha256(msg) {
    const h = new Uint32Array([
      0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
      0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ]);
    const len = msg.length;
    const bitLenHi = Math.floor(len / 536870912);
    const bitLen = len * 8;
    const withPad = (((len + 9) >> 6) + 1) << 6; // múltiplo de 64 con 9 bytes de relleno
    const buf = new Uint8Array(withPad);
    buf.set(msg);
    buf[len] = 0x80;
    const dv = new DataView(buf.buffer);
    dv.setUint32(withPad - 8, bitLenHi, false);
    dv.setUint32(withPad - 4, bitLen >>> 0, false);

    const w = new Uint32Array(64);
    for (let off = 0; off < withPad; off += 64) {
      for (let i = 0; i < 16; i++) w[i] = dv.getUint32(off + i * 4, false);
      for (let i = 16; i < 64; i++) {
        const a = w[i - 15], b = w[i - 2];
        const s0 = ((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3);
        const s1 = ((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
      }
      let a = h[0], b = h[1], c = h[2], d = h[3];
      let e = h[4], f = h[5], g = h[6], hh = h[7];
      for (let i = 0; i < 64; i++) {
        const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
        const ch = (e & f) ^ (~e & g);
        const t1 = (hh + S1 + ch + K256[i] + w[i]) >>> 0;
        const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
        const mj = (a & b) ^ (a & c) ^ (b & c);
        const t2 = (S0 + mj) >>> 0;
        hh = g; g = f; f = e;
        e = (d + t1) >>> 0;
        d = c; c = b; b = a;
        a = (t1 + t2) >>> 0;
      }
      h[0] = (h[0] + a) >>> 0; h[1] = (h[1] + b) >>> 0;
      h[2] = (h[2] + c) >>> 0; h[3] = (h[3] + d) >>> 0;
      h[4] = (h[4] + e) >>> 0; h[5] = (h[5] + f) >>> 0;
      h[6] = (h[6] + g) >>> 0; h[7] = (h[7] + hh) >>> 0;
    }
    const out = new Uint8Array(32);
    const odv = new DataView(out.buffer);
    for (let i = 0; i < 8; i++) odv.setUint32(i * 4, h[i], false);
    return out;
  }

  /* --------------------------------------------------- HMAC / PBKDF2 (SHA256) */
  function concat(...parts) {
    let n = 0;
    for (const p of parts) n += p.length;
    const r = new Uint8Array(n);
    let off = 0;
    for (const p of parts) { r.set(p, off); off += p.length; }
    return r;
  }

  function hmacSha256(key, data) {
    let k = key;
    if (k.length > 64) k = sha256(k);
    const pad = new Uint8Array(64);
    pad.set(k);
    const oKey = new Uint8Array(64);
    const iKey = new Uint8Array(64);
    for (let j = 0; j < 64; j++) {
      oKey[j] = pad[j] ^ 0x5c;
      iKey[j] = pad[j] ^ 0x36;
    }
    return sha256(concat(oKey, sha256(concat(iKey, data))));
  }

  /** PBKDF2-HMAC-SHA256, idéntico a hashlib.pbkdf2_hmac("sha256", ...). */
  function pbkdf2Sha256(password, salt, iterations, dkLen) {
    const hLen = 32;
    const blocks = Math.ceil(dkLen / hLen);
    const out = new Uint8Array(blocks * hLen);
    const ctr = new Uint8Array(salt.length + 4);
    ctr.set(salt, 0);
    for (let i = 1; i <= blocks; i++) {
      ctr[salt.length] = (i >>> 24) & 0xff;
      ctr[salt.length + 1] = (i >>> 16) & 0xff;
      ctr[salt.length + 2] = (i >>> 8) & 0xff;
      ctr[salt.length + 3] = i & 0xff;
      let u = hmacSha256(password, ctr);
      const t = u.slice();
      for (let j = 1; j < iterations; j++) {
        u = hmacSha256(password, u);
        for (let k = 0; k < hLen; k++) t[k] ^= u[k];
      }
      out.set(t, (i - 1) * hLen);
    }
    return out.slice(0, dkLen);
  }

  /* ----------------------------------------------------------------- AES-256 */
  function xtime(a) {
    return ((a << 1) ^ ((a & 0x80) ? 0x1b : 0)) & 0xff;
  }
  function mul(a, b) {
    let r = 0;
    while (b) {
      if (b & 1) r ^= a;
      a = xtime(a);
      b >>= 1;
    }
    return r & 0xff;
  }

  /** S-box = transformada afín sobre el inverso multiplicativo en GF(2^8). */
  const SBOX = (function buildSbox() {
    const inv = new Uint8Array(256);
    for (let i = 1; i < 256; i++) {
      for (let j = 1; j < 256; j++) {
        if (mul(i, j) === 1) { inv[i] = j; break; }
      }
    }
    const s = new Uint8Array(256);
    for (let i = 0; i < 256; i++) {
      const b = inv[i];
      s[i] =
        (b ^ ((b << 1) | (b >>> 7)) ^ ((b << 2) | (b >>> 6)) ^
               ((b << 3) | (b >>> 5)) ^ ((b << 4) | (b >>> 4)) ^ 0x63) & 0xff;
    }
    return s;
  })();

  const RCON = new Uint8Array([
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36, 0x6c, 0xd8, 0xab, 0x4d,
  ]);

  /** Expansión de clave genérica (128/192/256). */
  function expandKey(key) {
    const nk = key.length >> 2;
    const nr = nk + 6;
    const w = new Uint8Array(16 * (nr + 1));
    w.set(key, 0);
    for (let i = nk; i < 4 * (nr + 1); i++) {
      let t0 = w[(i - 1) * 4], t1 = w[(i - 1) * 4 + 1], t2 = w[(i - 1) * 4 + 2], t3 = w[(i - 1) * 4 + 3];
      if (i % nk === 0) {
        const tmp = t0;
        t0 = SBOX[t1] ^ RCON[i / nk - 1];
        t1 = SBOX[t2];
        t2 = SBOX[t3];
        t3 = SBOX[tmp];
      } else if (nk > 6 && i % nk === 4) {
        t0 = SBOX[t0]; t1 = SBOX[t1]; t2 = SBOX[t2]; t3 = SBOX[t3];
      }
      w[i * 4] = w[(i - nk) * 4] ^ t0;
      w[i * 4 + 1] = w[(i - nk) * 4 + 1] ^ t1;
      w[i * 4 + 2] = w[(i - nk) * 4 + 2] ^ t2;
      w[i * 4 + 3] = w[(i - nk) * 4 + 3] ^ t3;
    }
    return { w, nr };
  }

  /** Cifra un bloque de 16 bytes en `out` (aliasing permitido con `in`). */
  function aesEncryptBlock(w, nr, inBlock, out) {
    const s = new Uint8Array(16);
    for (let i = 0; i < 16; i++) s[i] = inBlock[i] ^ w[i];
    for (let round = 1; round <= nr; round++) {
      // SubBytes
      for (let i = 0; i < 16; i++) s[i] = SBOX[s[i]];
      // ShiftRows (estado column-major: byte i -> fila i%4)
      let t;
      t = s[1]; s[1] = s[5]; s[5] = s[9]; s[9] = s[13]; s[13] = t;
      t = s[2]; s[2] = s[10]; s[10] = t;
      t = s[6]; s[6] = s[14]; s[14] = t;
      t = s[15]; s[15] = s[11]; s[11] = s[7]; s[7] = s[3]; s[3] = t;
      // MixColumns (solo si no es la última ronda)
      if (round !== nr) {
        for (let c = 0; c < 4; c++) {
          const a0 = s[c * 4], a1 = s[c * 4 + 1], a2 = s[c * 4 + 2], a3 = s[c * 4 + 3];
          s[c * 4] = mul(a0, 2) ^ mul(a1, 3) ^ a2 ^ a3;
          s[c * 4 + 1] = a0 ^ mul(a1, 2) ^ mul(a2, 3) ^ a3;
          s[c * 4 + 2] = a0 ^ a1 ^ mul(a2, 2) ^ mul(a3, 3);
          s[c * 4 + 3] = mul(a0, 3) ^ a1 ^ a2 ^ mul(a3, 2);
        }
      }
      // AddRoundKey
      const off = round * 16;
      for (let i = 0; i < 16; i++) s[i] ^= w[off + i];
    }
    for (let i = 0; i < 16; i++) out[i] = s[i];
  }

  /* ---------------------------------------------------------------- AES-GCM */
  const ZERO16 = new Uint8Array(16);

  /** GHASH: Y = (Y ^ B) * H en GF(2^128), convención NIST (bit 0 = MSB). */
  function gfMul(x, y) {
    const Z = new Uint8Array(16);
    const V = new Uint8Array(16);
    V.set(y);
    for (let i = 0; i < 128; i++) {
      if ((x[i >> 3] >>> (7 - (i & 7))) & 1) {
        for (let j = 0; j < 16; j++) Z[j] ^= V[j];
      }
      const lsb = V[15] & 1;
      for (let j = 15; j > 0; j--) V[j] = ((V[j] >> 1) | ((V[j - 1] & 1) << 7)) & 0xff;
      V[0] = V[0] >>> 1;
      if (lsb) V[0] ^= 0xe1;
    }
    return Z;
  }

  function ghash(H, data) {
    let Y = new Uint8Array(16);
    const blocks = Math.floor(data.length / 16);
    for (let b = 0; b < blocks; b++) {
      const blk = data.subarray(b * 16, b * 16 + 16);
      for (let j = 0; j < 16; j++) Y[j] ^= blk[j];
      Y = gfMul(Y, H);
    }
    return Y;
  }

  function gcmCore(key) {
    const { w, nr } = expandKey(key);
    const H = new Uint8Array(16);
    aesEncryptBlock(w, nr, ZERO16, H);
    const j0 = new Uint8Array(16);
    const ek0 = new Uint8Array(16);
    return { w, nr, H, j0, ek0 };
  }

  function gctr(core, icb, data) {
    const out = new Uint8Array(data.length);
    const cb = new Uint8Array(16);
    cb.set(icb);
    const ks = new Uint8Array(16);
    let off = 0;
    while (off < data.length) {
      aesEncryptBlock(core.w, core.nr, cb, ks);
      const n = Math.min(16, data.length - off);
      for (let i = 0; i < n; i++) out[off + i] = data[off + i] ^ ks[i];
      off += n;
      // inc32 sobre los 4 últimos bytes
      for (let i = 15; i >= 12; i--) {
        if (++cb[i] !== 0) break;
      }
    }
    return out;
  }

  function gcmTag(core, aad, ct) {
    const la = new Uint8Array(16);
    const dv = new DataView(la.buffer);
    dv.setUint32(0, Math.floor((aad.length * 8) / 0x100000000), false);
    dv.setUint32(4, (aad.length * 8) >>> 0, false);
    dv.setUint32(8, Math.floor((ct.length * 8) / 0x100000000), false);
    dv.setUint32(12, (ct.length * 8) >>> 0, false);
    const pad = (16 - (aad.length % 16)) % 16;
    const pad2 = (16 - (ct.length % 16)) % 16;
    const buf = concat(aad, new Uint8Array(pad), ct, new Uint8Array(pad2), la);
    const S = ghash(core.H, buf);
    return gctr(core, core.j0, S);
  }

  function inc32(base) {
    const cb = new Uint8Array(base);
    for (let i = 15; i >= 12; i--) {
      if (++cb[i] !== 0) break;
    }
    return cb;
  }

  /**
   * AES-256-GCM. `nonce` debe ser 12 bytes.
   * Devuelve ciphertext || tag(16), igual que `AESGCM.encrypt` de Python y
   * `Cipher.doFinal` de Java con GCMParameterSpec(128, nonce).
   */
  function encrypt(key, nonce, plaintext, aad) {
    if (nonce.length !== 12) throw new Error('GCM: nonce debe ser 12 bytes');
    const core = gcmCore(key);
    core.j0.set(nonce, 0);
    core.j0[15] = 1;
    aesEncryptBlock(core.w, core.nr, core.j0, core.ek0);
    const ct = gctr(core, inc32(core.j0), plaintext);
    const tag = gcmTag(core, aad || new Uint8Array(0), ct);
    return concat(ct, tag);
  }

  /** Verifica el tag y devuelve el texto plano, o lanza si no autentica. */
  function decrypt(key, nonce, ctWithTag, aad) {
    if (nonce.length !== 12) throw new Error('GCM: nonce debe ser 12 bytes');
    if (ctWithTag.length < 16) throw new Error('GCM: ciphertext demasiado corto');
    const core = gcmCore(key);
    core.j0.set(nonce, 0);
    core.j0[15] = 1;
    aesEncryptBlock(core.w, core.nr, core.j0, core.ek0);
    const ct = ctWithTag.subarray(0, ctWithTag.length - 16);
    const tag = gcmTag(core, aad || new Uint8Array(0), ct);
    const given = ctWithTag.subarray(ctWithTag.length - 16);
    let diff = 0;
    for (let i = 0; i < 16; i++) diff |= tag[i] ^ given[i];
    if (diff !== 0) throw new Error('GCM: tag de autenticación inválido');
    return gctr(core, inc32(core.j0), ct);
  }

  /* ------------------------------------------------------------ API pública */
  const enc = new TextEncoder();
  const dec = new TextDecoder();

  const Crypto = {
    PBKDF2_ITERATIONS: 100000,
    PBKDF2_SALT: enc.encode('mic-stream-v1'), // Protocol.kt:30
    KEY_SIZE: 32,
    NONCE_SIZE: 12,
    TAG_SIZE: 16,

    sha256,
    hmacSha256,
    pbkdf2Sha256,
    encrypt,
    decrypt,

    /** Crypto.deriveKey("testpass") → 32 bytes. */
    deriveKey(password) {
      return pbkdf2Sha256(
        enc.encode(password),
        Crypto.PBKDF2_SALT,
        Crypto.PBKDF2_ITERATIONS,
        Crypto.KEY_SIZE
      );
    },

    /** Nonce v2 derivado: session(4 BE) || seq(4 BE) || 0^32 (PacketBuilder.kt:85). */
    deriveNonceV2(session, seq) {
      const n = new Uint8Array(12);
      const dv = new DataView(n.buffer);
      dv.setUint32(0, session >>> 0, false);
      dv.setUint32(4, seq >>> 0, false);
      return n;
    },

    hex(bytes) {
      let s = '';
      for (let i = 0; i < bytes.length; i++) s += bytes[i].toString(16).padStart(2, '0');
      return s;
    },

    unhex(h) {
      const out = new Uint8Array(h.length >> 1);
      for (let i = 0; i < out.length; i++) out[i] = parseInt(h.substr(i * 2, 2), 16);
      return out;
    },

    randomBytes(n) {
      const a = new Uint8Array(n);
      if (root.crypto && root.crypto.getRandomValues) root.crypto.getRandomValues(a);
      else for (let i = 0; i < n; i++) a[i] = (Math.random() * 256) | 0;
      return a;
    },

    utf8: enc.encode.bind(enc),
    fromUtf8: dec.decode.bind(dec),

    /**
     * Autoverificación contra los vectores reales del repositorio.
     *  - Clave derivada de "testpass" (PC/tests, PacketBuilderTest).
     *  - Paquete v2 completo byte a byte (PacketBuilderTest.kt:94-126).
     *  - El mismo paquete debe descifrar de vuelta al payload original.
     */
    selfTest() {
      const results = [];
      const key = Crypto.deriveKey('testpass');
      const KEY_HEX = 'bae7b0bd0b17ce0683c208e783807844a8b155fcb5e7c857f594576c69852c1d';
      results.push({
        name: 'PBKDF2-HMAC-SHA256(100k) de "testpass"',
        expect: KEY_HEX,
        got: Crypto.hex(key),
        ok: Crypto.hex(key) === KEY_HEX,
      });

      const payload = new Uint8Array(640);
      for (let i = 0; i < 640; i++) payload[i] = [0x10, 0x20, 0x30, 0x40][i % 4];

      const session = 0x01020304;
      const seq = 7;
      const sentMs = 1700000000000;
      const fbPort = 0x1234;
      const header = buildHeaderV2({
        format: 0, sampleRate: 16000, seq, session, sentMs, fbPort,
      });
      const nonce = Crypto.deriveNonceV2(session, seq);
      const body = Crypto.encrypt(key, nonce, payload, header);
      const packet = new Uint8Array(header.length + body.length);
      packet.set(header, 0);
      packet.set(body, header.length);

      const EXPECTED =
        '4d02003e8000000007010203040000018bcfe568001234' +
        'a0c11df4e1821d383864aab160055fa6c1fde52c4fc57d9c785aded13b4348cbf72fa3' +
        '10b90a7ea6525a2b1e81fabcb225a442a449fdf8246c63c14561b220777f94527f76f6a1' +
        'eaf05c3e33b0412619cde7d20874e592d2dfc2f3b2dfe5c25e2de7320516906510f35362f' +
        '796be1476b92da12970b7572c9cfe884b75bcae7c8e27e801795fd0f533cfa65d3b22e00b' +
        '91e1e963b26fef7e659e968cfadf872c9694a4d0bb5a507fb8f4d8762558c85693e515723' +
        'edf59f60d6728c53fd20a30520ff6798d6311589b4aa0aa160fea67450fe1eb16ceca9b86' +
        'cd8981e397df9779fcbcbb5d0e32351f1a0e2cb986e4e68a965885b5cf5f7162595777635' +
        '86d12d58fcac963549a1c5a706deea9138a153f78b714bed9004e514e5afc70c44e408b79' +
        '233b03a916e66d0ccf05bba37a66c880509845a12ea6cb845e147fb7bdaf2a3ec68220ff1b' +
        '6ea31029507d906e2a335b2c4ed1f34d3438392661cf8402ead2554035ea4c03ae8e04807' +
        '4ebdbcdb6f631d00684ceca4ee7485fbc6b628136b091e6567c1097e5c027a1de82b20817' +
        '98a3434edecc69117eb5c94d1d2c08c0c35891ce79b2a8fc520de03851086380e5c354fb5' +
        'aea06448098fc1cb33e1e1edf13d29ee74318a3cff5d9ef563a47a86deb9ebd6959e5a74e' +
        '87d6c4de96d645fa5f0139325052715514a6e4618c16e097395d7e774ead82dde7a5c9330' +
        '872ff5c9c458f4abf28ff9d97fe4e125fdfac86ed7e4677fc7d56cac24a69e11dba77917f' +
        '3835035944476715f986b243913bbf87ce704b4ef74ccf882cc932ae4d2d4c9bf553f41b6' +
        '23b0934a4b5f54ae6140ea49ba1cf6c4830c34fa33724cf6f35cea5900a008ca3ef20a6d5' +
        '5f01bb07cfa19bb626de3d1f705473d73d600d125051e7c16e62b0c3d948a49585d97518' +
        '29';

      results.push({
        name: 'Paquete v2 completo (23 + 640 + 16 = 679 B)',
        expect: EXPECTED.slice(0, 46) + '…' + EXPECTED.slice(-24) + ` (${EXPECTED.length / 2} B)`,
        got: Crypto.hex(packet).slice(0, 46) + '…' + Crypto.hex(packet).slice(-24) +
             ` (${packet.length} B)`,
        ok: Crypto.hex(packet) === EXPECTED,
      });

      let rt = null;
      let rtErr = '';
      try {
        rt = Crypto.decrypt(key, nonce, body, header);
      } catch (e) {
        rtErr = e.message;
      }
      results.push({
        name: 'Descifrado + verificación del tag',
        expect: 'payload original de 640 B recuperado',
        got: rt ? `${rt.length} B, idéntico: ${Crypto.hex(rt) === Crypto.hex(payload)}` : rtErr,
        ok: !!rt && Crypto.hex(rt) === Crypto.hex(payload),
      });

      let tamperOk = false;
      try {
        const bad = packet.slice();
        bad[8] = 0x08; // altera seq → el AAD cambia → tag inválido
        Crypto.decrypt(key, nonce, body.subarray(0), bad.subarray(0, 23));
        // (no debe llegar aquí)
      } catch (e) {
        tamperOk = true;
      }
      results.push({
        name: 'Alterar seq invalida el tag (AAD = cabecera)',
        expect: 'AuthError',
        got: tamperOk ? 'AuthError' : 'NO detectado',
        ok: tamperOk,
      });

      return results;
    },
  };

  /* Cabecera v2 reutilizada por el self-test (definida también en protocol.js;
   * aquí se mantiene una copia mínima para que el test sea autónomo). */
  function buildHeaderV2(o) {
    const h = new Uint8Array(23);
    const dv = new DataView(h.buffer);
    h[0] = 0x4d; // 'M'
    h[1] = 0x02; // versión 2
    h[2] = o.format & 0xff;
    dv.setUint16(3, o.sampleRate & 0xffff, false);
    dv.setUint32(5, o.seq >>> 0, false);
    dv.setUint32(9, o.session >>> 0, false);
    dv.setUint32(13, Math.floor(o.sentMs / 0x100000000), false);
    dv.setUint32(17, o.sentMs >>> 0, false);
    dv.setUint16(21, o.fbPort & 0xffff, false);
    return h;
  }

  MS.Crypto = Crypto;
})(typeof window !== 'undefined' ? window : globalThis);