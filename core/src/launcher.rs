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
use crate::lista_blanca::ancho;
use std::ptr::null;
use windows_sys::Win32::UI::Shell::ShellExecuteW;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_direccion_es_del_protocolo_del_launcher() {
        assert!(DIRECCION.starts_with("com.epicgames.launcher://apps/"));
        assert!(DIRECCION.ends_with("action=launch&silent=true"));
        // Sin espacios ni comillas que puedan romper la línea de comandos.
        assert!(!DIRECCION.contains(' ') && !DIRECCION.contains('"'));
    }
}
