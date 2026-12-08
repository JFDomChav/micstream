"""Genera vectores de referencia desde la implementación Python/C actual.

Se ejecuta en el host con el .venv existente del proyecto Python; no instala
nada. Los resultados se guardan en esta carpeta para los tests de Rust.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PC = ROOT.parent / "PC"
sys.path.insert(0, str(PC))

import numpy as np  # noqa: E402

import micstream_native  # noqa: E402
import mp_protocol  # noqa: E402

OUT = Path(__file__).resolve().parent
key = mp_protocol.derive_key("vector-de-prueba")

payload1 = bytes(range(64))
v1 = mp_protocol.build_packet(
    key,
    nonce=bytes(range(12)),
    seq=42,
    sample_rate=16000,
    channels=1,
    cipher=mp_protocol.CIPHER_AES_GCM,
    fmt=mp_protocol.FORMAT_PCM16,
    payload=payload1,
)

payload2 = bytes((i * 7) & 0xFF for i in range(80))
v2 = mp_protocol.build_packet_v2(
    key,
    session=0x01020304,
    seq=0x11223344,
    sample_rate=16000,
    format_id=mp_protocol.FORMAT_PCM16,
    sent_ms=0x0102030405060708,
    fb_port=5005,
    payload=payload2,
)

feedback = mp_protocol.build_feedback(1234, 0x55667788)

# Remuestreador: 160 muestras de un tono de 440 Hz a 16 kHz -> 48 kHz.
n = 160
t = np.arange(n, dtype=np.float64) / 16000.0
samples = np.rint(0.5 * np.sin(2 * np.pi * 440.0 * t) * 32767.0).astype(np.int16)
resampler = micstream_native.ResamplerNative(16000, 48000, 0)
resampled = resampler.process(samples)
resampler.close()

vectors = {
    "key_hex": key.hex(),
    "v1_hex": v1.hex(),
    "v2_hex": v2.hex(),
    "feedback_hex": feedback.hex(),
    "resampler_input": [int(x) for x in samples],
    "resampler_output": [int(x) for x in resampled[:96]],
}
(OUT / "reference_vectors.json").write_text(json.dumps(vectors), encoding="utf-8")
print("v1", v1.hex())
print("v2", v2.hex())
print("feedback", feedback.hex())
print("resampler_out", len(resampled), vectors["resampler_output"][:16])
