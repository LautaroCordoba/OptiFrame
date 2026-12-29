//! Abrir Fortnite desde el programa, a través del launcher de Epic.
//!
//! NO VERIFICADO: el identificador de Fortnite dentro de la dirección sale de lo que
//! circula en la comunidad, no de una documentación de Epic. Si no abre, el launcher sigue
//! funcionando a mano.
//!
//! Se abre con `ShellExecuteW`, que es lo que hace Windows al hacer clic en un enlace: busca
//! el programa registrado para `com.epicgames.launcher://` y se lo entrega. (Probado y
//! descartado: pasarle la dirección a `explorer.exe` abre la carpeta Documentos.)
use crate::error::{AppError, Res};
use crate::lista_blanca::{ancho, carpeta_conocida, verificar_archivo, Acceso};
use std::ptr::null;
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, ShellExecuteW};

/// Dirección que le pide al launcher abrir Fortnite sin mostrar su ventana.
pub const DIRECCION: &str = "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true";
/// SW_SHOWNORMAL
const MOSTRAR: i32 = 1;

/// Le pide al launcher de Epic que abra Fortnite. No espera a que el juego arranque: quien
/// llama lo detecta listando procesos.
pub fn abrir_fortnite() -> Res<()> {
    // SAFETY: cadenas terminadas en nulo que viven durante la llamada.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            ancho("open").as_ptr(),
            ancho(DIRECCION).as_ptr(),
            null(),
            null(),
            MOSTRAR,
        )
    };
    // ShellExecute devuelve un valor mayor que 32 si pudo; si no, un código de error.
    match r as isize {
        n if n > 32 => Ok(()),
        31 => Err(AppError::Otro(
            "Windows no tiene registrado el launcher de Epic: abrí Fortnite a mano".into(),
        )),
        n => Err(AppError::Win32 {
            api: "ShellExecuteW",
            codigo: n as u32,
        }),
    }
}

/// Parámetros de lanzamiento que el launcher de Epic tiene activados para Fortnite (los de
/// "Argumentos adicionales de línea de comandos"), normalizados con un espacio entre cada uno.
/// Solo lee el archivo del launcher; `None` si no hay ninguno o no se pudo leer.
pub fn parametros_actuales() -> Option<String> {
    let ruta = carpeta_conocida(&FOLDERID_LocalAppData)
        .ok()?
        .join(r"EpicGamesLauncher\Saved\Config\WindowsEditor\GameUserSettings.ini");
    verificar_archivo(&ruta, Acceso::Leer).ok()?;
    parametros_de(&texto_de(&std::fs::read(&ruta).ok()?))
}

/// Texto de un .ini en UTF-8 (con o sin BOM) o UTF-16.
fn texto_de(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
}

fn parametros_de(texto: &str) -> Option<String> {
    let (mut activado, mut args) = (false, String::new());
    for l in texto.lines() {
        let Some((clave, valor)) = l.split_once('=') else {
            continue;
        };
        if clave.ends_with(":Fortnite_AdditionalCommandsEnabled") {
            activado = valor.trim().eq_ignore_ascii_case("true");
        } else if clave.ends_with(":Fortnite_AdditionalCommands") {
            args = valor.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    (activado && !args.is_empty()).then_some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_los_parametros_solo_si_estan_activados() {
        let ini = "[Launcher]\nfn:abc:Fortnite_AdditionalCommandsEnabled=True\nfn:abc:Fortnite_AdditionalCommands=-NOSPLASH   -HIGH\nOtro=1\n";
        assert_eq!(parametros_de(ini).as_deref(), Some("-NOSPLASH -HIGH"));
        let apagado = ini.replace("=True", "=False");
        assert_eq!(parametros_de(&apagado), None);
        assert_eq!(parametros_de("[Launcher]\nOtro=1\n"), None);
        assert_eq!(texto_de(b"\xEF\xBB\xBFhola"), "hola");
    }

    /// Prueba manual en una PC con el launcher de Epic: muestra los parámetros activados.
    /// `cargo test -p optiframe-core parametros_reales -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn parametros_reales() {
        println!("parámetros: {:?}", parametros_actuales());
    }

    #[test]
    fn la_direccion_es_del_protocolo_del_launcher() {
        assert!(DIRECCION.starts_with("com.epicgames.launcher://apps/"));
        assert!(DIRECCION.ends_with("action=launch&silent=true"));
        // Sin espacios ni comillas que puedan romper la línea de comandos.
        assert!(!DIRECCION.contains(' ') && !DIRECCION.contains('"'));
    }
}
