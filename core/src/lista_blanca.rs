//! LISTA BLANCA CERRADA: las únicas rutas y claves de registro que el programa puede
//! leer, escribir o borrar. Todo acceso a archivos del usuario y al registro pasa por acá.
//! Cualquier otra operación es un error (`AppError::NoPermitido`).
use crate::error::{AppError, Res};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD, REG_SZ,
};
use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

/// Clave IFEO del ejecutable del juego (HKLM). Única clave de registro que se escribe.
pub const IFEO_FORTNITE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\FortniteClient-Win64-Shipping.exe";
pub const IFEO_PERF: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\FortniteClient-Win64-Shipping.exe\PerfOptions";
/// Claves de registro de solo lectura (ficha de hardware). La segunda es un prefijo.
pub const REG_CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
pub const REG_GPU: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const REG_ESCRITURA: [&str; 2] = [IFEO_FORTNITE, IFEO_PERF];
/// Planificación de GPU acelerada por hardware (solo lectura: `HwSchMode`, 2 = activada).
pub const REG_GRAFICOS: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
/// Preferencia de GPU por aplicación de Windows (HKCU). Solo se toca el valor cuyo nombre es la
/// ruta del ejecutable del juego.
pub const REG_USUARIO_GPU: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

/// Único archivo del juego que se modifica: la configuración del usuario.
pub const SUFIJO_INI: &str = r"\fortnitegame\saved\config\windowsclient\gameusersettings.ini";
/// Configuración del launcher de Epic: solo lectura, para saber qué parámetros de lanzamiento
/// tiene activados Fortnite.
pub const SUFIJO_LAUNCHER: &str =
    r"\epicgameslauncher\saved\config\windowseditor\gameusersettings.ini";
/// Log del juego: solo lectura, para separar el lobby de la partida.
pub const SUFIJO_LOG: &str = r"\fortnitegame\saved\logs\fortnitegame.log";
/// Carpeta de datos propia (journal, backups, log, informes), junto al ejecutable.
pub const DIR_DATOS: &str = "backup_optimizacion";
/// Perfiles de hardware externos, junto al ejecutable (solo lectura).
pub const DIR_PERFILES: &str = "perfiles";
/// Datos del Epic Games Launcher: `<ProgramData>\Epic` (solo lectura). Se resuelve con la
/// carpeta conocida de Windows, no con `C:\ProgramData`, que puede estar en otra unidad.
pub fn dir_epic() -> Res<PathBuf> {
    Ok(carpeta_conocida(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramData)?.join("Epic"))
}
// Carpetas de limpieza (borrado): ver `cleanup::carpetas()`, resueltas con carpetas conocidas.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Acceso {
    Leer,
    Escribir,
}

/// Carpeta del ejecutable.
pub fn dir_programa() -> Res<PathBuf> {
    let exe = std::env::current_exe().map_err(AppError::io("ubicar el ejecutable"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| AppError::Otro("el ejecutable no tiene carpeta".into()))
}

/// Carpeta en Archivos de programa: solo un administrador puede escribir ahí. Guarda lo que
/// se ejecuta con permisos altos (herramienta de NVIDIA y copia para recuperar).
pub fn dir_protegida() -> Res<PathBuf> {
    Ok(carpeta_conocida(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles)?.join("OptiFrame"))
}

/// Para la copia de recuperación: la carpeta de datos del programa que abrió la sesión.
fn datos_anotados() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe != dir_protegida().ok()?.join(crate::watchdog::COPIA) {
        return None;
    }
    let texto = std::fs::read_to_string(exe.with_file_name(crate::watchdog::COPIA_DATOS)).ok()?;
    Some(PathBuf::from(texto.trim()))
}

/// Carpeta de datos propia; se crea si no existe.
pub fn dir_datos() -> Res<PathBuf> {
    let d = match datos_anotados() {
        Some(d) => d,
        None => dir_programa()?.join(DIR_DATOS),
    };
    std::fs::create_dir_all(&d).map_err(AppError::io("crear la carpeta de datos"))?;
    Ok(d)
}

/// Rechaza enlaces simbólicos y junctions en la ruta o en cualquiera de sus carpetas.
pub fn sin_enlaces(ruta: &Path) -> Res<()> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    for p in ruta.ancestors() {
        if let Ok(m) = std::fs::symlink_metadata(p) {
            if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(AppError::NoPermitido(format!(
                    "enlace o junction en {}",
                    p.display()
                )));
            }
        }
    }
    Ok(())
}

/// Verifica que un archivo esté en la lista blanca para el acceso pedido.
pub fn verificar_archivo(ruta: &Path, acceso: Acceso) -> Res<()> {
    sin_enlaces(ruta)?;
    let texto = ruta.to_string_lossy().to_lowercase();
    if texto.contains("..") {
        return Err(AppError::NoPermitido(ruta.display().to_string()));
    }
    let prog = dir_programa()?;
    let permitido = texto.ends_with(SUFIJO_INI)
        || ruta.starts_with(dir_datos()?)
        // Solo lectura: perfiles, manifiestos, el log del juego y la carpeta del programa.
        || (acceso == Acceso::Leer
            && (texto.ends_with(SUFIJO_LOG)
                || texto.ends_with(SUFIJO_LAUNCHER)
                || ruta.starts_with(&prog)
                || dir_epic().is_ok_and(|epic| ruta.starts_with(epic))));
    if permitido {
        Ok(())
    } else {
        Err(AppError::NoPermitido(ruta.display().to_string()))
    }
}

/// Cadena UTF-16 terminada en nulo para la API de Windows.
pub fn ancho(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Texto desde un búfer UTF-16 (hasta el primer nulo).
pub fn de_ancho(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Texto desde un puntero UTF-16 terminado en nulo.
///
/// # Safety
/// `p` debe ser nulo o apuntar a una cadena UTF-16 terminada en nulo.
pub unsafe fn de_puntero(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Carpeta conocida de Windows (SHGetKnownFolderPath), sin usar variables de entorno.
pub fn carpeta_conocida(id: &GUID) -> Res<PathBuf> {
    let mut p: *mut u16 = null_mut();
    // SAFETY: `p` recibe un búfer que liberamos con CoTaskMemFree, haya o no error.
    let (hr, texto) = unsafe {
        let hr = SHGetKnownFolderPath(id, 0, null_mut(), &mut p);
        let texto = de_puntero(p);
        CoTaskMemFree(p as *const _);
        (hr, texto)
    };
    if hr < 0 || texto.is_empty() {
        return Err(AppError::Win32 {
            api: "SHGetKnownFolderPath",
            codigo: hr as u32,
        });
    }
    Ok(PathBuf::from(texto))
}

// ---------------------------------------------------------------- registro (HKLM y una clave de HKCU)

struct Clave(HKEY);
impl Drop for Clave {
    fn drop(&mut self) {
        // SAFETY: el handle proviene de RegOpenKeyExW/RegCreateKeyExW.
        unsafe { RegCloseKey(self.0) };
    }
}

fn permitido(sub: &str, acceso: Acceso) -> Res<()> {
    let escritura = REG_ESCRITURA.iter().any(|c| c.eq_ignore_ascii_case(sub));
    let lectura = escritura
        || sub.eq_ignore_ascii_case(REG_CPU)
        || sub.eq_ignore_ascii_case(REG_GRAFICOS)
        || sub
            .to_ascii_lowercase()
            .starts_with(&REG_GPU.to_ascii_lowercase());
    if (acceso == Acceso::Escribir && escritura) || (acceso == Acceso::Leer && lectura) {
        Ok(())
    } else {
        Err(AppError::NoPermitido(format!("registro HKLM\\{sub}")))
    }
}

fn abrir(sub: &str, derechos: u32) -> Res<Option<Clave>> {
    abrir_en(HKEY_LOCAL_MACHINE, sub, derechos)
}

fn abrir_en(raiz: HKEY, sub: &str, derechos: u32) -> Res<Option<Clave>> {
    let mut h: HKEY = null_mut();
    // SAFETY: punteros válidos durante la llamada.
    let r = unsafe {
        RegOpenKeyExW(
            raiz,
            ancho(sub).as_ptr(),
            0,
            derechos | KEY_WOW64_64KEY,
            &mut h,
        )
    };
    match r {
        ERROR_SUCCESS => Ok(Some(Clave(h))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        codigo => Err(AppError::Win32 {
            api: "RegOpenKeyExW",
            codigo,
        }),
    }
}

/// Lee los bytes crudos de un valor. `None` si la clave o el valor no existen.
pub fn reg_leer(sub: &str, valor: &str) -> Res<Option<Vec<u8>>> {
    permitido(sub, Acceso::Leer)?;
    let Some(k) = abrir(sub, KEY_QUERY_VALUE)? else {
        return Ok(None);
    };
    let nombre = ancho(valor);
    let mut tam = 0u32;
    // SAFETY: primera llamada solo consulta el tamaño.
    let r = unsafe {
        RegQueryValueExW(
            k.0,
            nombre.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            &mut tam,
        )
    };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegQueryValueExW",
            codigo: r,
        });
    }
    let mut buf = vec![0u8; tam as usize];
    // SAFETY: `buf` tiene `tam` bytes.
    let r = unsafe {
        RegQueryValueExW(
            k.0,
            nombre.as_ptr(),
            null(),
            null_mut(),
            buf.as_mut_ptr(),
            &mut tam,
        )
    };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegQueryValueExW",
            codigo: r,
        });
    }
    buf.truncate(tam as usize);
    Ok(Some(buf))
}

pub fn reg_leer_dword(sub: &str, valor: &str) -> Res<Option<u32>> {
    Ok(reg_leer(sub, valor)?.and_then(|b| {
        b.get(..4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    }))
}

pub fn reg_leer_texto(sub: &str, valor: &str) -> Res<Option<String>> {
    Ok(reg_leer(sub, valor)?.map(|b| {
        let u: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        de_ancho(&u).trim().to_string()
    }))
}

pub fn reg_escribir_dword(sub: &str, valor: &str, dato: u32) -> Res<()> {
    permitido(sub, Acceso::Escribir)?;
    let mut h: HKEY = null_mut();
    // SAFETY: punteros válidos durante la llamada.
    let r = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            ancho(sub).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            null(),
            &mut h,
            null_mut(),
        )
    };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegCreateKeyExW",
            codigo: r,
        });
    }
    let k = Clave(h);
    let bytes = dato.to_le_bytes();
    // SAFETY: `bytes` vive durante la llamada.
    let r = unsafe { RegSetValueExW(k.0, ancho(valor).as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegSetValueExW",
            codigo: r,
        });
    }
    Ok(())
}

/// Solo el ejecutable del juego, con ruta absoluta y sin ".." ni comillas.
fn exe_de_gpu_permitido(exe: &str) -> Res<()> {
    let minus = exe.to_lowercase();
    if minus.ends_with(r"\fortniteclient-win64-shipping.exe")
        && Path::new(exe).is_absolute()
        && !minus.contains("..")
        && !exe.contains('"')
    {
        Ok(())
    } else {
        Err(AppError::NoPermitido(format!(
            "preferencia de GPU para {exe}"
        )))
    }
}

/// Preferencia de GPU de Windows para el ejecutable del juego (por ejemplo `GpuPreference=2;`).
/// `None` si no hay ninguna.
pub fn gpu_app_leer(exe: &str) -> Res<Option<String>> {
    exe_de_gpu_permitido(exe)?;
    let Some(k) = abrir_en(HKEY_CURRENT_USER, REG_USUARIO_GPU, KEY_QUERY_VALUE)? else {
        return Ok(None);
    };
    let nombre = ancho(exe);
    let mut tam = 0u32;
    // SAFETY: la primera llamada solo consulta el tamaño.
    let r = unsafe {
        RegQueryValueExW(
            k.0,
            nombre.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            &mut tam,
        )
    };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegQueryValueExW",
            codigo: r,
        });
    }
    let mut buf = vec![0u8; tam as usize];
    // SAFETY: `buf` tiene `tam` bytes.
    let r = unsafe {
        RegQueryValueExW(
            k.0,
            nombre.as_ptr(),
            null(),
            null_mut(),
            buf.as_mut_ptr(),
            &mut tam,
        )
    };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegQueryValueExW",
            codigo: r,
        });
    }
    buf.truncate(tam as usize);
    let u: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Ok(Some(de_ancho(&u).trim().to_string()))
}

/// Fija (o con `None` borra) la preferencia de GPU del ejecutable del juego.
pub fn gpu_app_escribir(exe: &str, valor: Option<&str>) -> Res<()> {
    exe_de_gpu_permitido(exe)?;
    let Some(valor) = valor else {
        let Some(k) = abrir_en(HKEY_CURRENT_USER, REG_USUARIO_GPU, KEY_SET_VALUE)? else {
            return Ok(());
        };
        // SAFETY: handle y nombre válidos.
        let r = unsafe { RegDeleteValueW(k.0, ancho(exe).as_ptr()) };
        return match r {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            codigo => Err(AppError::Win32 {
                api: "RegDeleteValueW",
                codigo,
            }),
        };
    };
    let mut h: HKEY = null_mut();
    // SAFETY: punteros válidos durante la llamada.
    let r = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            ancho(REG_USUARIO_GPU).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut h,
            null_mut(),
        )
    };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegCreateKeyExW",
            codigo: r,
        });
    }
    let k = Clave(h);
    let datos: Vec<u8> = ancho(valor).iter().flat_map(|u| u.to_le_bytes()).collect();
    // SAFETY: `datos` vive durante la llamada.
    let r = unsafe {
        RegSetValueExW(
            k.0,
            ancho(exe).as_ptr(),
            0,
            REG_SZ,
            datos.as_ptr(),
            datos.len() as u32,
        )
    };
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegSetValueExW",
            codigo: r,
        });
    }
    Ok(())
}

/// Borra un valor. No es error que no exista.
pub fn reg_borrar_valor(sub: &str, valor: &str) -> Res<()> {
    permitido(sub, Acceso::Escribir)?;
    let Some(k) = abrir(sub, KEY_SET_VALUE)? else {
        return Ok(());
    };
    // SAFETY: handle y nombre válidos.
    let r = unsafe { RegDeleteValueW(k.0, ancho(valor).as_ptr()) };
    match r {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        codigo => Err(AppError::Win32 {
            api: "RegDeleteValueW",
            codigo,
        }),
    }
}

/// Borra una clave solo si quedó sin valores ni subclaves (no pisa datos ajenos).
pub fn reg_borrar_clave_si_vacia(sub: &str) -> Res<()> {
    permitido(sub, Acceso::Escribir)?;
    let Some(k) = abrir(sub, KEY_QUERY_VALUE)? else {
        return Ok(());
    };
    let (mut subclaves, mut valores) = (0u32, 0u32);
    // SAFETY: solo pedimos los dos contadores.
    let r = unsafe {
        RegQueryInfoKeyW(
            k.0,
            null_mut(),
            null_mut(),
            null(),
            &mut subclaves,
            null_mut(),
            null_mut(),
            &mut valores,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    drop(k);
    if r != ERROR_SUCCESS {
        return Err(AppError::Win32 {
            api: "RegQueryInfoKeyW",
            codigo: r,
        });
    }
    if subclaves == 0 && valores == 0 {
        // SAFETY: nombre válido durante la llamada.
        let r =
            unsafe { RegDeleteKeyExW(HKEY_LOCAL_MACHINE, ancho(sub).as_ptr(), KEY_WOW64_64KEY, 0) };
        if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
            return Err(AppError::Win32 {
                api: "RegDeleteKeyExW",
                codigo: r,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registro_fuera_de_lista_es_error() {
        assert!(matches!(
            reg_leer(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "x"),
            Err(AppError::NoPermitido(_))
        ));
        // La ficha de hardware es de solo lectura: no se puede escribir ahí.
        assert!(matches!(
            reg_escribir_dword(REG_CPU, "x", 1),
            Err(AppError::NoPermitido(_))
        ));
    }

    #[test]
    fn el_log_del_juego_se_puede_leer_pero_no_escribir() {
        let log = Path::new(r"C:\Users\x\AppData\Local\FortniteGame\Saved\Logs\FortniteGame.log");
        assert!(verificar_archivo(log, Acceso::Leer).is_ok());
        assert!(verificar_archivo(log, Acceso::Escribir).is_err());
    }

    #[test]
    fn la_config_del_launcher_se_puede_leer_pero_no_escribir() {
        let ini = Path::new(
            r"C:\Users\x\AppData\Local\EpicGamesLauncher\Saved\Config\WindowsEditor\GameUserSettings.ini",
        );
        assert!(verificar_archivo(ini, Acceso::Leer).is_ok());
        assert!(verificar_archivo(ini, Acceso::Escribir).is_err());
    }

    #[test]
    fn la_preferencia_de_gpu_solo_vale_para_el_exe_del_juego() {
        let bueno =
            r"C:\Juegos\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe";
        assert!(exe_de_gpu_permitido(bueno).is_ok());
        assert!(exe_de_gpu_permitido(r"C:\Windows\System32\cmd.exe").is_err());
        assert!(exe_de_gpu_permitido(r"..\FortniteClient-Win64-Shipping.exe").is_err());
        assert!(exe_de_gpu_permitido(r"C:\a\..\b\FortniteClient-Win64-Shipping.exe").is_err());
        assert!(exe_de_gpu_permitido("FortniteClient-Win64-Shipping.exe").is_err());
    }

    /// Prueba manual: escribe y borra de verdad la preferencia de GPU del juego en HKCU.
    /// `cargo test -p optiframe-core preferencia_gpu_real -- --ignored`.
    #[test]
    #[ignore]
    fn preferencia_gpu_real() {
        let carpeta = crate::hardware::carpeta_fortnite().unwrap().unwrap();
        let exe = carpeta
            .join(r"FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe")
            .to_string_lossy()
            .into_owned();
        let antes = gpu_app_leer(&exe).unwrap();
        gpu_app_escribir(&exe, Some("GpuPreference=2;")).unwrap();
        assert_eq!(
            gpu_app_leer(&exe).unwrap().as_deref(),
            Some("GpuPreference=2;")
        );
        gpu_app_escribir(&exe, antes.as_deref()).unwrap();
        assert_eq!(gpu_app_leer(&exe).unwrap(), antes);
    }

    #[test]
    fn archivo_fuera_de_lista_es_error() {
        let ajeno = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
        assert!(matches!(
            verificar_archivo(ajeno, Acceso::Escribir),
            Err(AppError::NoPermitido(_))
        ));
        assert!(matches!(
            verificar_archivo(ajeno, Acceso::Leer),
            Err(AppError::NoPermitido(_))
        ));
    }
}
