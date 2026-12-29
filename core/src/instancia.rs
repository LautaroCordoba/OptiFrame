//! Una sola copia del programa a la vez: una segunda tomaría la sesión activa de la primera
//! por un cierre sucio y la restauraría en plena partida.
use crate::lista_blanca::ancho;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};

const NOMBRE: &str = r"Global\OptiFrame";
const SYNCHRONIZE: u32 = 0x0010_0000;

fn crear(nombre: &str) -> bool {
    // SAFETY: cadena terminada en nulo. El handle no se cierra: dura lo que dure el proceso.
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, ancho(nombre).as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Toma la marca de instancia única. `false` si ya hay otra copia abierta.
pub fn tomar() -> bool {
    crear(NOMBRE)
}

/// ¿Hay otra copia abierta? Lo pregunta el vigía, que no toma la marca.
pub fn hay_otra() -> bool {
    // SAFETY: cadena terminada en nulo; el handle abierto se cierra enseguida.
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, ancho(NOMBRE).as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_segunda_toma_falla() {
        let nombre = format!(r"Local\OptiFrame-test-{}", std::process::id());
        assert!(crear(&nombre));
        assert!(!crear(&nombre));
    }
}
