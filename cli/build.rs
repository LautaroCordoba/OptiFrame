// Manifiesto de elevación sin dependencias: el enlazador de MSVC lo genera y lo embebe.
// Alternativa descartada: embed-resource + archivo .rc (una dependencia de build más).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        // DLL importadas: solo desde System32.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
