fn main() {
    if let Err(e) = slint_build::compile("ui/app.slint") {
        println!("cargo:warning=no se pudo compilar la interfaz: {e}");
        std::process::exit(1);
    }
    // Mismo manifiesto de elevación que la consola: lo genera el enlazador de MSVC.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        // DLL importadas: solo desde System32.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
