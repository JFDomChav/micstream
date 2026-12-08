//! Autodiagnóstico de la app empaquetada.

use std::fmt::Write as _;
use std::fs;

use micstream_core::audio::{list_input_devices, list_output_devices};
use micstream_core::opus::OpusDecoder;
use micstream_core::paths::{data_dir, selfcheck_path};
use micstream_core::profiles;

pub fn run() -> String {
    let mut out = String::new();
    let mut failed = 0usize;

    let _ = writeln!(out, "MicStream {}", micstream_core::version());
    let _ = writeln!(out, "Plataforma : {}", std::env::consts::OS);
    let _ = writeln!(out, "Datos      : {}", data_dir().display());
    let _ = writeln!(out);

    let mut check = |name: &str, result: Result<String, String>| match result {
        Ok(detail) => {
            let _ = writeln!(out, "[OK   ] {name}: {detail}");
        }
        Err(detail) => {
            failed += 1;
            let _ = writeln!(out, "[FALLO] {name}: {detail}");
        }
    };

    check(
        "Carpeta de datos",
        fs::metadata(data_dir())
            .map(|_| data_dir().display().to_string())
            .map_err(|e| e.to_string()),
    );

    check("Base de datos de perfiles", {
        let path = micstream_core::paths::data_path("profiles.db");
        match profiles::list_profiles(&path) {
            Ok(list) => Ok(format!("{} perfiles", list.len())),
            Err(e) => Err(e.to_string()),
        }
    });

    check("Audio (salidas)", {
        let devices = list_output_devices();
        Ok(format!("{} dispositivos", devices.len()))
    });

    check("Audio (entradas)", {
        let devices = list_input_devices();
        Ok(format!("{} dispositivos", devices.len()))
    });

    check(
        "Opus (libopus)",
        match OpusDecoder::new() {
            Ok(_) => Ok("decodificador creado".into()),
            Err(e) => Err(e),
        },
    );

    check("Cifrado (AES-GCM/PBKDF2)", {
        let key = micstream_core::protocol::derive_key("clave-de-prueba");
        Ok(format!("{} bytes de clave", key.len()))
    });

    check(
        "Socket UDP",
        match std::net::UdpSocket::bind("0.0.0.0:0") {
            Ok(sock) => Ok(format!("{:?}", sock.local_addr().ok())),
            Err(e) => Err(e.to_string()),
        },
    );

    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "RESULTADO: {}",
        if failed == 0 {
            "TODO OK".to_string()
        } else {
            format!("{failed} FALLO(S)")
        }
    );
    let path = selfcheck_path();
    let _ = fs::write(&path, &out);
    let _ = writeln!(out, "Informe: {}", path.display());
    out
}
