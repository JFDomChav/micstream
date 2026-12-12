fn main() {
    println!("cargo:rerun-if-changed=ui/main.slint");
    println!("cargo:rerun-if-changed=ui/logo.png");
    println!("cargo:rerun-if-changed=ui/connect.png");
    println!("cargo:rerun-if-changed=ui/icon.png");
    println!("cargo:rerun-if-changed=assets/logo.ico");

    slint_build::compile("ui/main.slint").expect("Slint UI");

    // Icono del ejecutable (Explorador, barra de tareas y bandeja).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("assets")
            .join("logo.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon.to_str().expect("ruta del icono"))
            .set("FileDescription", "MicStream - receptor UDP con GUI nativa")
            .set("ProductName", "MicStream")
            .set("OriginalFilename", "MicStream.exe");
        res.compile().expect("icono de Windows");
    }
}
