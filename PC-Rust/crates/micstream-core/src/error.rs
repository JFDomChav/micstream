//! Errores del núcleo.

use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("paquete demasiado corto: {got} < {min}")]
    TooShort { got: usize, min: usize },
    #[error("magic inválido")]
    BadMagic,
    #[error("versión inválida: {0}")]
    BadVersion(u8),
    #[error("cipher no soportado: {0}")]
    UnsupportedCipher(u8),
    #[error("formato no soportado: {0}")]
    UnsupportedFormat(u8),
    #[error("autenticación fallida (¿contraseña incorrecta?)")]
    Auth,
    #[error("campo inválido: {0}")]
    Invalid(&'static str),
}

pub type ProtocolResult<T> = Result<T, ProtocolError>;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no hay dispositivos de audio: {0}")]
    NoDevice(String),
    #[error("no se pudo abrir el dispositivo: {0}")]
    Open(String),
    #[error("configuración de audio no soportada: {0}")]
    Config(String),
    #[error("error de audio: {0}")]
    Runtime(String),
}

#[derive(Debug, Error)]
pub enum SessionError {
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("no se pudo iniciar el receptor: {0}")]
    Start(String),
}
