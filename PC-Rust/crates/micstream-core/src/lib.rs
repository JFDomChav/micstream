//! Núcleo de MicStream: protocolo, cifrado, red, DSP y audio.

pub mod audio;
pub mod eq;
pub mod error;
pub mod ip;
pub mod jitter;
pub mod net;
pub mod opus;
pub mod overlay_cfg;
pub mod paths;
pub mod pipeline;
pub mod plc;
pub mod profiles;
pub mod protocol;
pub mod resample;
pub mod ring;
pub mod session;
pub mod spectrum;
pub mod stats;
pub mod worker;

pub use error::{AudioError, ProtocolError, SessionError};
pub use pipeline::{DecryptedPacket, Pipeline, PipelineConfig};
pub use session::{Session, SessionConfig, SessionStats};
pub use stats::{Counters, CountersSnapshot, NetSnapshot};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
