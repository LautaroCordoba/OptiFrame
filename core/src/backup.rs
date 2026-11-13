//! Copias de seguridad previas a cualquier cambio: copia exacta del .ini (con sus
//! atributos) y punto de restauración de Windows.
use crate::error::{AppError, Res};
use crate::lista_blanca::{dir_datos, verificar_archivo, Acceso};
use crate::{logger, processes};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Copia exacta del .ini a la carpeta de datos. `fs::copy` usa CopyFileExW, que conserva
/// los atributos del archivo (incluido solo lectura).
pub fn copiar_ini(ruta: &Path) -> Res<PathBuf> {
    verificar_archivo(ruta, Acceso::Leer)?;
    let destino = dir_datos()?.join(format!("GameUserSettings.{}.ini", logger::ahora_archivo()));
    std::fs::copy(ruta, &destino).map_err(AppError::io("copiar el .ini al backup"))?;
    let (a, b) = (
        std::fs::read(ruta).map_err(AppError::io("releer el .ini"))?,
        std::fs::read(&destino).map_err(AppError::io("releer el backup"))?,
    );
    if a != b {
        return Err(AppError::Otro(
            "el backup del .ini no coincide con el original".into(),
        ));
    }
    Ok(destino)
}

/// Backups del .ini guardados, del más nuevo al más viejo.
pub fn listar() -> Res<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir_datos()?)
        .map_err(AppError::io("listar los backups"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            n.starts_with("GameUserSettings.") && n.ends_with(".ini")
        })
        .collect();
    v.sort();
    v.reverse();
    Ok(v)
}

/// Crea un punto de restauración de Windows. Si falla, quien llama avisa y sigue.
// shortcut: usa Checkpoint-Computer de PowerShell en vez de SRSetRestorePointW (que exige
// inicializar seguridad COM); pasar a la API si hace falta distinguir los motivos de fallo.
// Windows crea como mucho un punto cada 24 h salvo configuración: en ese caso no hace nada.
pub fn punto_restauracion() -> Res<()> {
    let (codigo, salida) = processes::ejecutar(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Checkpoint-Computer -Description 'BroukenFPS' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop",
        ],
        Duration::from_secs(120),
    )?;
    match codigo {
        Some(0) => Ok(()),
        _ => Err(AppError::Otro(format!(
            "no se pudo crear el punto de restauración: {}",
            salida.lines().next().unwrap_or("sin detalle")
        ))),
    }
}
