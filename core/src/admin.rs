//! Elevación y usuarios: verificación en runtime del token del proceso y detección de
//! que el usuario elevado no es el de la sesión interactiva (UAC con otra cuenta).
use crate::error::{AppError, Res};
use crate::fortnite_ini::ruta_ini;
use crate::lista_blanca::{carpeta_conocida, de_ancho, de_puntero};
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::LibraryLoader::{
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::RemoteDesktop::{
    WTSFreeMemory, WTSQuerySessionInformationW, WTSUserName, WTS_CURRENT_SESSION,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_UserProfiles};

/// ¿El proceso corre elevado? (el manifiesto lo pide; esto lo comprueba en runtime)
pub fn es_admin() -> bool {
    // SAFETY: el token se cierra siempre; TOKEN_ELEVATION es un struct plano.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut e as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        );
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

pub fn exigir_admin() -> Res<()> {
    if es_admin() {
        Ok(())
    } else {
        Err(AppError::NoAdmin)
    }
}

/// Las DLL que se carguen por nombre salen solo de System32, no de la carpeta del .exe (que
/// suele ser escribible por cualquiera). Las importadas al arrancar las cubre build.rs.
pub fn dll_solo_del_sistema() {
    // SAFETY: solo cambia el orden de búsqueda de este proceso.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// Usuario con el que corre el proceso (el elevado).
fn usuario_proceso() -> String {
    let mut buf = [0u16; 257];
    let mut n = buf.len() as u32;
    // SAFETY: búfer y tamaño válidos.
    if unsafe { GetUserNameW(buf.as_mut_ptr(), &mut n) } == 0 {
        return String::new();
    }
    de_ancho(&buf)
}

/// Usuario de la sesión interactiva (el que está sentado frente a la PC).
fn usuario_interactivo() -> String {
    let mut p: *mut u16 = null_mut();
    let mut n = 0u32;
    // SAFETY: la API reserva el búfer y lo liberamos con WTSFreeMemory.
    unsafe {
        if WTSQuerySessionInformationW(null_mut(), WTS_CURRENT_SESSION, WTSUserName, &mut p, &mut n)
            == 0
        {
            return String::new();
        }
        let s = de_puntero(p);
        WTSFreeMemory(p as *mut _);
        s
    }
}

/// `true` si se elevó con una cuenta distinta a la de la sesión: en ese caso el
/// LocalAppData del proceso no es el del jugador.
pub fn usuario_elevado_distinto() -> bool {
    let (a, b) = (usuario_proceso(), usuario_interactivo());
    !a.is_empty() && !b.is_empty() && !a.eq_ignore_ascii_case(&b)
}

/// Archivos GameUserSettings.ini candidatos. Con el mismo usuario es uno solo (el del
/// LocalAppData propio); con un usuario elevado distinto se listan los de todos los
/// perfiles para que el usuario elija.
pub fn inis_candidatos() -> Res<Vec<PathBuf>> {
    if !usuario_elevado_distinto() {
        let ini = ruta_ini(&carpeta_conocida(&FOLDERID_LocalAppData)?);
        return Ok(if ini.is_file() { vec![ini] } else { Vec::new() });
    }
    let perfiles = carpeta_conocida(&FOLDERID_UserProfiles)?;
    let mut v: Vec<PathBuf> = std::fs::read_dir(&perfiles)
        .map_err(AppError::io("listar los perfiles de usuario"))?
        .filter_map(|e| e.ok())
        .map(|e| ruta_ini(&e.path().join(r"AppData\Local")))
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    Ok(v)
}
