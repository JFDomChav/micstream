//! Protocolo de paquetes UDP cifrados de MicStream.
//!
//! Compatible byte a byte con `PC/mp_protocol.py` y la app Android:
//! - v1: cabecera de 14 B + nonce de 12 B + ciphertext/tag.
//! - v2: cabecera de 23 B, nonce derivado de `session || seq || 0`, sin nonce
//!   explícito. La cabecera es el *associated data* de AES-256-GCM.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::Sha256;

use crate::error::{ProtocolError, ProtocolResult};

pub const MAGIC_1: u8 = 0x4D;
pub const MAGIC_2: u8 = 0x50;
pub const MAGIC: [u8; 2] = [MAGIC_1, MAGIC_2];

pub const VERSION_1: u8 = 1;
pub const VERSION_2: u8 = 2;

pub const CIPHER_AES_GCM: u8 = 0;
pub const FORMAT_PCM16: u8 = 0;
pub const FORMAT_OPUS: u8 = 1;

pub const HEADER_SIZE: usize = 14;
pub const NONCE_SIZE: usize = 12;
pub const TAG_SIZE: usize = 16;
pub const MIN_PACKET_SIZE: usize = HEADER_SIZE + NONCE_SIZE + TAG_SIZE;

pub const HEADER_V2_SIZE: usize = 23;
pub const MIN_PACKET_V2_SIZE: usize = HEADER_V2_SIZE + TAG_SIZE;

pub const PBKDF2_ITERATIONS: u32 = 100_000;
pub const PBKDF2_SALT: &[u8] = b"mic-stream-v1";
pub const KEY_SIZE: usize = 32;

pub const FEEDBACK_MAGIC: &[u8; 4] = b"MSFB";
pub const FEEDBACK_SIZE: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPacket {
    pub version: u8,
    pub cipher: u8,
    pub format: u8,
    pub channels: u8,
    pub sample_rate: u32,
    pub seq: u32,
    pub session: u32,
    pub sent_ms: u64,
    pub fb_port: u16,
    pub payload: Vec<u8>,
}

impl AudioPacket {
    pub fn duration_ms(&self) -> f32 {
        match self.format {
            FORMAT_OPUS => 20.0,
            _ => {
                if self.sample_rate == 0 {
                    0.0
                } else {
                    self.payload.len() as f32 / (2.0 * self.sample_rate as f32) * 1000.0
                }
            }
        }
    }
}

/// Deriva la clave AES-256 de 32 bytes a partir de la contraseña compartida.
pub fn derive_key(password: &str) -> [u8; KEY_SIZE] {
    let mut key = [0u8; KEY_SIZE];
    pbkdf2::pbkdf2_hmac::<Sha256>(
        password.as_bytes(),
        PBKDF2_SALT,
        PBKDF2_ITERATIONS,
        &mut key,
    );
    key
}

pub fn random_nonce() -> [u8; NONCE_SIZE] {
    let mut nonce = [0u8; NONCE_SIZE];
    getrandom::getrandom(&mut nonce).expect("getrandom no disponible");
    nonce
}

pub fn random_session() -> u32 {
    let mut buf = [0u8; 4];
    getrandom::getrandom(&mut buf).expect("getrandom no disponible");
    u32::from_be_bytes(buf)
}

fn cipher(key: &[u8]) -> ProtocolResult<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| ProtocolError::Invalid("clave AES inválida"))
}

fn v2_nonce(session: u32, seq: u32) -> [u8; NONCE_SIZE] {
    let mut nonce = [0u8; NONCE_SIZE];
    nonce[0..4].copy_from_slice(&session.to_be_bytes());
    nonce[4..8].copy_from_slice(&seq.to_be_bytes());
    nonce
}

#[allow(clippy::too_many_arguments)]
pub fn build_packet(
    key: &[u8],
    nonce: &[u8],
    seq: u32,
    sample_rate: u32,
    channels: u8,
    cipher_id: u8,
    fmt: u8,
    payload: &[u8],
) -> ProtocolResult<Vec<u8>> {
    if nonce.len() != NONCE_SIZE {
        return Err(ProtocolError::Invalid("nonce debe tener 12 bytes"));
    }
    let mut header = Vec::with_capacity(HEADER_SIZE);
    header.extend_from_slice(&MAGIC);
    header.push(VERSION_1);
    header.push(cipher_id);
    header.push(fmt);
    header.push(channels);
    header.extend_from_slice(&sample_rate.to_be_bytes());
    header.extend_from_slice(&seq.to_be_bytes());

    let cipher = cipher(key)?;
    let n = Nonce::from_slice(nonce);
    let body = cipher
        .encrypt(
            n,
            Payload {
                msg: payload,
                aad: &header,
            },
        )
        .map_err(|_| ProtocolError::Auth)?;

    let mut out = Vec::with_capacity(header.len() + NONCE_SIZE + body.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub fn build_packet_v2(
    key: &[u8],
    session: u32,
    seq: u32,
    sample_rate: u32,
    format_id: u8,
    sent_ms: u64,
    fb_port: u16,
    payload: &[u8],
) -> ProtocolResult<Vec<u8>> {
    let mut header = Vec::with_capacity(HEADER_V2_SIZE);
    header.push(MAGIC_1);
    header.push(VERSION_2);
    header.push(format_id);
    header.extend_from_slice(&(sample_rate as u16).to_be_bytes());
    header.extend_from_slice(&seq.to_be_bytes());
    header.extend_from_slice(&session.to_be_bytes());
    header.extend_from_slice(&sent_ms.to_be_bytes());
    header.extend_from_slice(&fb_port.to_be_bytes());

    let nonce = v2_nonce(session, seq);
    let cipher = cipher(key)?;
    let body = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: payload,
                aad: &header,
            },
        )
        .map_err(|_| ProtocolError::Auth)?;

    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&body);
    Ok(out)
}

/// Puerto de feedback del emisor si el paquete es un v2 bien formado.
pub fn parse_fb_port(data: &[u8]) -> Option<u16> {
    if data.len() < HEADER_V2_SIZE || data[0] != MAGIC_1 || data[1] != VERSION_2 {
        return None;
    }
    Some(u16::from_be_bytes([data[21], data[22]]))
}

pub fn parse_packet(key: &[u8], data: &[u8]) -> ProtocolResult<AudioPacket> {
    if data.len() < 2 {
        return Err(ProtocolError::TooShort {
            got: data.len(),
            min: 2,
        });
    }
    if data[0] != MAGIC_1 {
        return Err(ProtocolError::BadMagic);
    }
    if data[1] == MAGIC_2 {
        parse_v1(key, data)
    } else if data[1] == VERSION_2 {
        parse_v2(key, data)
    } else {
        Err(ProtocolError::BadVersion(data[1]))
    }
}

fn parse_v1(key: &[u8], data: &[u8]) -> ProtocolResult<AudioPacket> {
    if data.len() < MIN_PACKET_SIZE {
        return Err(ProtocolError::TooShort {
            got: data.len(),
            min: MIN_PACKET_SIZE,
        });
    }
    let version = data[2];
    let cipher_id = data[3];
    let fmt = data[4];
    let channels = data[5];
    let sample_rate = u32::from_be_bytes([data[6], data[7], data[8], data[9]]);
    let seq = u32::from_be_bytes([data[10], data[11], data[12], data[13]]);
    if version != VERSION_1 {
        return Err(ProtocolError::BadVersion(version));
    }
    if cipher_id != CIPHER_AES_GCM {
        return Err(ProtocolError::UnsupportedCipher(cipher_id));
    }
    if fmt != FORMAT_PCM16 {
        return Err(ProtocolError::UnsupportedFormat(fmt));
    }
    let header = &data[..HEADER_SIZE];
    let nonce = &data[HEADER_SIZE..HEADER_SIZE + NONCE_SIZE];
    let body = &data[HEADER_SIZE + NONCE_SIZE..];
    let cipher = cipher(key)?;
    let payload = cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: body,
                aad: header,
            },
        )
        .map_err(|_| ProtocolError::Auth)?;
    Ok(AudioPacket {
        version: VERSION_1,
        cipher: cipher_id,
        format: fmt,
        channels,
        sample_rate,
        seq,
        session: 0,
        sent_ms: 0,
        fb_port: 0,
        payload,
    })
}

fn parse_v2(key: &[u8], data: &[u8]) -> ProtocolResult<AudioPacket> {
    if data.len() < MIN_PACKET_V2_SIZE {
        return Err(ProtocolError::TooShort {
            got: data.len(),
            min: MIN_PACKET_V2_SIZE,
        });
    }
    let fmt = data[2];
    let sample_rate = u16::from_be_bytes([data[3], data[4]]) as u32;
    let seq = u32::from_be_bytes([data[5], data[6], data[7], data[8]]);
    let session = u32::from_be_bytes([data[9], data[10], data[11], data[12]]);
    let sent_ms = u64::from_be_bytes([
        data[13], data[14], data[15], data[16], data[17], data[18], data[19], data[20],
    ]);
    let fb_port = u16::from_be_bytes([data[21], data[22]]);
    if fmt != FORMAT_PCM16 && fmt != FORMAT_OPUS {
        return Err(ProtocolError::UnsupportedFormat(fmt));
    }
    let header = &data[..HEADER_V2_SIZE];
    let nonce = v2_nonce(session, seq);
    let body = &data[HEADER_V2_SIZE..];
    let cipher = cipher(key)?;
    let payload = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: body,
                aad: header,
            },
        )
        .map_err(|_| ProtocolError::Auth)?;
    Ok(AudioPacket {
        version: VERSION_2,
        cipher: CIPHER_AES_GCM,
        format: fmt,
        channels: 1,
        sample_rate,
        seq,
        session,
        sent_ms,
        fb_port,
        payload,
    })
}

pub fn build_feedback(loss_bp: u32, echo_seq: u32) -> [u8; FEEDBACK_SIZE] {
    let mut out = [0u8; FEEDBACK_SIZE];
    out[0..4].copy_from_slice(FEEDBACK_MAGIC);
    out[4..8].copy_from_slice(&loss_bp.to_be_bytes());
    out[8..12].copy_from_slice(&echo_seq.to_be_bytes());
    out
}

pub fn parse_feedback(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < FEEDBACK_SIZE || &data[0..4] != FEEDBACK_MAGIC {
        return None;
    }
    let loss = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    let echo = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
    Some((loss, echo))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> [u8; 32] {
        derive_key("clave-de-prueba")
    }

    #[test]
    fn key_derivation_is_stable() {
        let k = key();
        assert_eq!(k.len(), 32);
        assert_eq!(k, derive_key("clave-de-prueba"));
        assert_ne!(k, derive_key("otra"));
    }

    #[test]
    fn v1_roundtrip() {
        let k = key();
        let nonce = [7u8; 12];
        let payload = (0..640u16).map(|i| (i * 3) as u8).collect::<Vec<_>>();
        let pkt = build_packet(
            &k,
            &nonce,
            42,
            16000,
            1,
            CIPHER_AES_GCM,
            FORMAT_PCM16,
            &payload,
        )
        .unwrap();
        let parsed = parse_packet(&k, &pkt).unwrap();
        assert_eq!(parsed.version, VERSION_1);
        assert_eq!(parsed.seq, 42);
        assert_eq!(parsed.sample_rate, 16000);
        assert_eq!(parsed.payload, payload);
    }

    #[test]
    fn v2_roundtrip() {
        let k = key();
        let payload = (0..960u16).map(|i| (i * 5) as u8).collect::<Vec<_>>();
        let pkt = build_packet_v2(
            &k,
            0xDEAD_BEEF,
            17,
            48000,
            FORMAT_OPUS,
            123456789,
            5005,
            &payload,
        )
        .unwrap();
        assert_eq!(parse_fb_port(&pkt), Some(5005));
        let parsed = parse_packet(&k, &pkt).unwrap();
        assert_eq!(parsed.version, VERSION_2);
        assert_eq!(parsed.session, 0xDEAD_BEEF);
        assert_eq!(parsed.seq, 17);
        assert_eq!(parsed.sent_ms, 123456789);
        assert_eq!(parsed.fb_port, 5005);
        assert_eq!(parsed.format, FORMAT_OPUS);
        assert_eq!(parsed.payload, payload);
    }

    #[test]
    fn tampering_is_rejected() {
        let k = key();
        let mut pkt = build_packet_v2(&k, 1, 1, 48000, FORMAT_PCM16, 0, 0, &[1, 2, 3, 4]).unwrap();
        pkt[5] ^= 0xFF;
        assert_eq!(parse_packet(&k, &pkt), Err(ProtocolError::Auth));
        let mut pkt = build_packet_v2(&k, 1, 1, 48000, FORMAT_PCM16, 0, 0, &[1, 2, 3, 4]).unwrap();
        let last = pkt.len() - 1;
        pkt[last] ^= 0x01;
        assert!(parse_packet(&k, &pkt).is_err());
    }

    #[test]
    fn wrong_password_is_auth_error() {
        let pkt = build_packet_v2(&key(), 1, 1, 48000, FORMAT_PCM16, 0, 0, &[0u8; 32]).unwrap();
        assert_eq!(
            parse_packet(&derive_key("mala"), &pkt),
            Err(ProtocolError::Auth)
        );
    }

    #[test]
    fn rejects_short_and_bad_magic() {
        assert!(matches!(
            parse_packet(&key(), &[0x4D]),
            Err(ProtocolError::TooShort { .. })
        ));
        assert_eq!(parse_packet(&key(), &[0, 0]), Err(ProtocolError::BadMagic));
        assert!(matches!(
            parse_packet(&key(), &[0x4D, 9]),
            Err(ProtocolError::BadVersion(9))
        ));
    }

    #[test]
    fn feedback_roundtrip() {
        let fb = build_feedback(123, 456);
        assert_eq!(parse_feedback(&fb), Some((123, 456)));
        assert_eq!(parse_feedback(&[0u8; 12]), None);
    }

    #[test]
    fn random_session_is_not_constant() {
        let a = random_session();
        let b = random_session();
        assert_ne!(a, b);
    }
}
