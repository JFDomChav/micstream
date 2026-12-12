//! Decodificador Opus mediante libopus estático.
//!
//! El receptor nunca codifica; solo decodifica los paquetes del preset Opus.
//! La API de libopus escribe en un buffer preasignado y no reserva memoria en
//! cada paquete, por lo que se puede usar desde el callback de audio.

use std::ffi::c_void;

#[cfg(target_os = "windows")]
mod mingw_fortify {
    //! libopus se compiló con `_FORTIFY_SOURCE` (lo añade su configure) y
    //! MinGW-w64 no trae los símbolos `*_chk`. Se implementan aquí de forma
    //! equivalente y segura para poder enlazar el binario estático.

    use std::ffi::c_void;

    #[no_mangle]
    pub unsafe extern "C" fn __memcpy_chk(
        dest: *mut c_void,
        src: *const c_void,
        len: usize,
        destlen: usize,
    ) -> *mut c_void {
        if len > destlen {
            std::process::abort();
        }
        std::ptr::copy_nonoverlapping(src as *const u8, dest as *mut u8, len);
        dest
    }

    #[no_mangle]
    pub unsafe extern "C" fn __memmove_chk(
        dest: *mut c_void,
        src: *const c_void,
        len: usize,
        destlen: usize,
    ) -> *mut c_void {
        if len > destlen {
            std::process::abort();
        }
        std::ptr::copy(src as *const u8, dest as *mut u8, len);
        dest
    }

    #[no_mangle]
    pub unsafe extern "C" fn __memset_chk(
        dest: *mut c_void,
        value: i32,
        len: usize,
        destlen: usize,
    ) -> *mut c_void {
        if len > destlen {
            std::process::abort();
        }
        std::ptr::write_bytes(dest as *mut u8, value as u8, len);
        dest
    }
}

const OPUS_OK: i32 = 0;
const OPUS_RATE: i32 = 48000;
const MAX_FRAME: usize = 5760; // 120 ms a 48 kHz

#[link(name = "opus")]
extern "C" {
    fn opus_decoder_create(fs: i32, channels: i32, error: *mut i32) -> *mut c_void;
    fn opus_decode(
        st: *mut c_void,
        data: *const u8,
        len: i32,
        pcm: *mut i16,
        frame_size: i32,
        decode_fec: i32,
    ) -> i32;
    fn opus_decoder_destroy(st: *mut c_void);
    fn opus_strerror(error: i32) -> *const std::os::raw::c_char;
}

pub const MAX_OPUS_SAMPLES: usize = MAX_FRAME;

pub struct OpusDecoder {
    ptr: *mut c_void,
}

// SAFETY: el decodificador se usa desde un único hilo (callback de audio) y
// libopus no comparte estado global mutable entre decodificadores.
unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
    pub fn new() -> Result<Self, String> {
        let mut error = 0i32;
        let ptr = unsafe { opus_decoder_create(OPUS_RATE, 1, &mut error) };
        if ptr.is_null() || error != OPUS_OK {
            return Err(format!("opus_decoder_create falló ({error})"));
        }
        Ok(Self { ptr })
    }

    /// Decodifica un paquete Opus a PCM i16 mono 48 kHz. Devuelve el número de
    /// muestras escritas en `out`.
    pub fn decode(&mut self, data: &[u8], out: &mut [i16]) -> Result<usize, i32> {
        let capacity = out.len().min(MAX_FRAME) as i32;
        let ret = unsafe {
            opus_decode(
                self.ptr,
                data.as_ptr(),
                data.len() as i32,
                out.as_mut_ptr(),
                capacity,
                0,
            )
        };
        if ret < 0 {
            Err(ret)
        } else {
            Ok(ret as usize)
        }
    }

    pub fn error_text(code: i32) -> String {
        unsafe {
            let ptr = opus_strerror(code);
            if ptr.is_null() {
                return format!("error {code}");
            }
            std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { opus_decoder_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_decoder() {
        let decoder = OpusDecoder::new().expect("libopus no disponible");
        drop(decoder);
    }

    #[test]
    fn invalid_packet_is_an_error() {
        let mut decoder = OpusDecoder::new().unwrap();
        let mut out = vec![0i16; MAX_OPUS_SAMPLES];
        assert!(decoder.decode(&[0xFF; 3], &mut out).is_err());
    }
}
