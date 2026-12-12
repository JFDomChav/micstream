//! Paridad con los vectores de referencia del protocolo y del remuestreador.

use micstream_core::protocol::{
    build_feedback, build_packet, build_packet_v2, derive_key, CIPHER_AES_GCM, FORMAT_PCM16,
};
use micstream_core::resample::Resampler;
use serde_json::Value;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn protocol_matches_reference_vectors() {
    let text = include_str!("data/reference_vectors.json");
    let value: Value = serde_json::from_str(text).unwrap();
    let key = derive_key("vector-de-prueba");
    assert_eq!(hex(value["key_hex"].as_str().unwrap()), key.to_vec());

    let payload1: Vec<u8> = (0..64u8).collect();
    let v1 = build_packet(
        &key,
        &(0..12u8).collect::<Vec<_>>(),
        42,
        16000,
        1,
        CIPHER_AES_GCM,
        FORMAT_PCM16,
        &payload1,
    )
    .unwrap();
    assert_eq!(v1, hex(value["v1_hex"].as_str().unwrap()));

    let payload2: Vec<u8> = (0..80u32).map(|i| ((i * 7) & 0xFF) as u8).collect();
    let v2 = build_packet_v2(
        &key,
        0x0102_0304,
        0x1122_3344,
        16000,
        FORMAT_PCM16,
        0x0102_0304_0506_0708,
        5005,
        &payload2,
    )
    .unwrap();
    assert_eq!(v2, hex(value["v2_hex"].as_str().unwrap()));
    assert_eq!(
        build_feedback(1234, 0x5566_7788).to_vec(),
        hex(value["feedback_hex"].as_str().unwrap())
    );
}

#[test]
fn resampler_matches_reference_vectors() {
    let text = include_str!("data/reference_vectors.json");
    let value: Value = serde_json::from_str(text).unwrap();
    let input: Vec<i16> = value["resampler_input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap() as i16)
        .collect();
    let expected: Vec<i16> = value["resampler_output"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap() as i16)
        .collect();
    let mut resampler = Resampler::new(16000, 48000, 0, 8192);
    let out = resampler.process(&input);
    assert!(out.len() >= expected.len());
    assert_eq!(&out[..expected.len()], expected.as_slice());
}
