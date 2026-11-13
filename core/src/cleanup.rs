//! Limpieza manual, fuera de la sesión. Cada carpeta es opcional y pertenece a una lista
//! cerrada. No se siguen enlaces simbólicos ni junctions y los archivos en uso se saltan.
use crate::error::{AppError, Res};
use crate::lista_blanca::{carpeta_conocida, sin_enlaces};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Windows};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const AVISO_CACHE: &str = "El primer partido posterior va a tener tirones mientras se regenera. \
                           Solo conviene si sospechás que la caché está corrupta.";

pub struct Carpeta {
    pub nombre: &'static str,
    pub ruta: PathBuf,
    /// Las cachés de shaders vienen desactivadas por defecto.
    pub por_defecto: bool,
    pub advertencia: Option<&'static str>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resultado {
    pub bytes_liberados: u64,
    pub borrados: u64,
    pub saltados: u64,
}

/// Lista cerrada de carpetas que se pueden limpiar.
pub fn carpetas() -> Res<Vec<Carpeta>> {
    let local = carpeta_conocida(&FOLDERID_LocalAppData)?;
    let windows = carpeta_conocida(&FOLDERID_Windows)?;
    Ok(vec![
        Carpeta {
            nombre: "Temporales del usuario",
            ruta: local.join("Temp"),
            por_defecto: true,
            advertencia: None,
        },
        Carpeta {
            nombre: "Temporales de Windows",
            ruta: windows.join("Temp"),
            por_defecto: true,
            advertencia: None,
        },
        Carpeta {
            nombre: "Caché de shaders de NVIDIA",
            ruta: local.join(r"NVIDIA\DXCache"),
            por_defecto: false,
            advertencia: Some(AVISO_CACHE),
        },
        Carpeta {
            nombre: "Caché de shaders de DirectX",
            ruta: local.join("D3DSCache"),
            por_defecto: false,
            advertencia: Some(AVISO_CACHE),
        },
    ])
}

fn es_enlace(m: &std::fs::Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Tamaño total de una carpeta, sin entrar en enlaces.
pub fn medir(dir: &Path) -> u64 {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return 0;
    };
    entradas
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            std::fs::symlink_metadata(e.path())
                .ok()
                .map(|m| (e.path(), m))
        })
        .map(|(p, m)| match (es_enlace(&m), m.is_dir()) {
            (true, _) => 0,
            (false, true) => medir(&p),
            (false, false) => m.len(),
        })
        .sum()
}

/// Borra el contenido de `dir` (no la carpeta). Los enlaces no se siguen ni se borran.
fn vaciar(dir: &Path, r: &mut Resultado) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for ruta in entradas.filter_map(|e| e.ok()).map(|e| e.path()) {
        let Ok(m) = std::fs::symlink_metadata(&ruta) else {
            continue;
        };
        if es_enlace(&m) {
            r.saltados += 1;
        } else if m.is_dir() {
            vaciar(&ruta, r);
            let _ = std::fs::remove_dir(&ruta); // falla si quedó algo en uso: está bien
        } else if std::fs::remove_file(&ruta).is_ok() {
            r.bytes_liberados += m.len();
            r.borrados += 1;
        } else {
            r.saltados += 1; // en uso o sin permiso
        }
    }
}

/// Limpia una de las carpetas de la lista cerrada.
pub fn limpiar(c: &Carpeta) -> Res<Resultado> {
    if !carpetas()?.iter().any(|x| x.ruta == c.ruta) {
        return Err(AppError::NoPermitido(c.ruta.display().to_string()));
    }
    sin_enlaces(&c.ruta)?;
    let mut r = Resultado::default();
    vaciar(&c.ruta, &mut r);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vacia_el_contenido_y_mide() {
        let dir =
            std::env::temp_dir().join(format!("broukenfps-test-{}-limpieza", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.tmp"), [0u8; 10]).unwrap();
        std::fs::write(dir.join(r"sub\b.tmp"), [0u8; 5]).unwrap();
        assert_eq!(medir(&dir), 15);
        let mut r = Resultado::default();
        vaciar(&dir, &mut r);
        assert_eq!(
            r,
            Resultado {
                bytes_liberados: 15,
                borrados: 2,
                saltados: 0
            }
        );
        assert!(dir.exists() && !dir.join("sub").exists());
    }

    #[test]
    fn carpeta_fuera_de_la_lista_es_error() {
        let ajena = Carpeta {
            nombre: "x",
            ruta: PathBuf::from(r"C:\Users"),
            por_defecto: true,
            advertencia: None,
        };
        assert!(matches!(limpiar(&ajena), Err(AppError::NoPermitido(_))));
    }
}
