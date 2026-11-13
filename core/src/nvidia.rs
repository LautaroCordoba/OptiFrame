//! Módulo NVIDIA, detrás del trait `GpuVendor`. Genera un perfil .nip mínimo para
//! NVIDIA Profile Inspector y, si la herramienta está en la carpeta del programa, lo
//! importa previo backup. Para AMD e Intel no hay herramienta equivalente: no hay módulo.
//!
//! TODO lo de este archivo que depende del driver o de Profile Inspector (los ID de los
//! ajustes, el formato del .nip y sus argumentos de línea de comandos) es NO VERIFICADO:
//! no hay un .nip exportado de referencia. Por eso el módulo está desactivado por defecto.
use crate::error::{AppError, Res};
use crate::hardware::Fabricante;
use crate::lista_blanca::{dir_datos, dir_programa};
use crate::processes;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const INSPECTOR: &str = "nvidiaProfileInspector.exe";
const MARCA: &str = "nvidia_aplicado.txt";
const NIP: &str = "broukenfps_fortnite.nip";

/// (nombre, id, valor). Los ID son los que circulan en perfiles públicos de Profile
/// Inspector; dependen de la versión del driver y NO están verificados.
const AJUSTES: [(&str, u32, u32); 4] = [
    (
        "Power management mode: prefer maximum performance",
        0x1057_EB71,
        1,
    ),
    (
        "Texture filtering quality: high performance",
        0x00CE_2691,
        20,
    ),
    ("Vertical Sync: force off", 0x00A8_79CF, 0x0841_6747),
    // "On", no "Ultra": con Reflex activo en el juego el modo del driver queda anulado.
    ("Low latency mode: on", 0x0005_F543, 1),
];

pub trait GpuVendor {
    fn nombre(&self) -> &'static str;
    /// Genera el archivo de perfil y devuelve su ruta (no lo importa).
    fn generar_perfil(&self) -> Res<PathBuf>;
    /// ¿Está la herramienta para importarlo automáticamente?
    fn herramienta(&self) -> Option<PathBuf>;
    fn pasos_manuales(&self) -> Vec<String>;
}

/// Módulo del fabricante detectado. `None` para AMD, Intel y desconocidos.
pub fn proveedor(f: Fabricante) -> Option<Box<dyn GpuVendor>> {
    (f == Fabricante::Nvidia).then(|| Box::new(Nvidia) as Box<dyn GpuVendor>)
}

pub struct Nvidia;

/// Contenido del .nip. Cada ajuste lleva el comentario UNVERIFIED.
pub fn contenido_nip() -> String {
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n<ArrayOfProfile>\r\n  <Profile>\r\n    \
         <!-- UNVERIFIED: formato y nombre de perfil sin contrastar con un .nip exportado -->\r\n    \
         <ProfileName>Fortnite</ProfileName>\r\n    <Executeables>\r\n      \
         <string>fortniteclient-win64-shipping.exe</string>\r\n    </Executeables>\r\n    <Settings>\r\n",
    );
    for (nombre, id, valor) in AJUSTES {
        x.push_str(&format!(
            "      <!-- UNVERIFIED: ID 0x{id:08X} depende de la versión del driver -->\r\n      \
             <ProfileSetting>\r\n        <SettingNameInfo>{nombre}</SettingNameInfo>\r\n        \
             <SettingID>{id}</SettingID>\r\n        <SettingValue>{valor}</SettingValue>\r\n        \
             <ValueType>Dword</ValueType>\r\n      </ProfileSetting>\r\n"
        ));
    }
    x.push_str("    </Settings>\r\n  </Profile>\r\n</ArrayOfProfile>\r\n");
    x
}

/// Lista de lo no verificado, para mostrar al usuario y para docs/NO_VERIFICADO.md.
pub fn no_verificado() -> Vec<String> {
    let mut v: Vec<String> = AJUSTES
        .iter()
        .map(|(n, id, _)| format!("ID 0x{id:08X} ({n})"))
        .collect();
    v.push("Formato del .nip y nombre del perfil".into());
    v.push("Argumentos -exportCustomized y -silentImport de Profile Inspector".into());
    v
}

impl GpuVendor for Nvidia {
    fn nombre(&self) -> &'static str {
        "NVIDIA"
    }

    fn generar_perfil(&self) -> Res<PathBuf> {
        let ruta = dir_datos()?.join(NIP);
        // Profile Inspector exporta en UTF-16 LE con BOM.
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(contenido_nip().encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&ruta, bytes).map_err(AppError::io("escribir el perfil .nip"))?;
        Ok(ruta)
    }

    fn herramienta(&self) -> Option<PathBuf> {
        let p = dir_programa().ok()?.join(INSPECTOR);
        p.is_file().then_some(p)
    }

    fn pasos_manuales(&self) -> Vec<String> {
        vec![
            format!("Para importar el perfil a mano: abrí NVIDIA Profile Inspector y usá \"Import user defined profiles\" con el archivo {NIP} de la carpeta backup_optimizacion."),
            "En el juego: NVIDIA Reflex Low Latency en On + Boost (si no aparece en el menú con tu tarjeta, no está disponible).".into(),
        ]
    }
}

fn marca() -> Res<PathBuf> {
    Ok(dir_datos()?.join(MARCA))
}

/// ¿Hay un perfil importado por el programa pendiente de revertir?
pub fn aplicado() -> Res<bool> {
    Ok(marca()?.is_file())
}

fn inspector(args: &[&str]) -> Res<()> {
    let exe = Nvidia.herramienta().ok_or_else(|| {
        AppError::Otro(format!(
            "{INSPECTOR} no está en la carpeta del programa: importá el .nip a mano"
        ))
    })?;
    let datos = dir_datos()?;
    match processes::ejecutar_en(
        Some(&datos),
        &exe.to_string_lossy(),
        args,
        Duration::from_secs(60),
    )? {
        (Some(0), _) => Ok(()),
        (codigo, _) => Err(AppError::Otro(format!(
            "Profile Inspector terminó con el código {codigo:?}"
        ))),
    }
}

/// Exporta los perfiles personalizados como backup y recién entonces importa el .nip.
/// Si el backup no aparece, no se importa nada.
pub fn aplicar() -> Res<()> {
    let nip = Nvidia.generar_perfil()?;
    let datos = dir_datos()?;
    let inicio = SystemTime::now();
    inspector(&["-exportCustomized"])?;
    // El backup es el .nip nuevo que dejó la exportación en la carpeta de datos.
    let backup = std::fs::read_dir(&datos)
        .map_err(AppError::io("buscar el backup de NVIDIA"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.extension().map(|x| x.eq_ignore_ascii_case("nip")) == Some(true)
                && *p != nip
                && std::fs::metadata(p)
                    .ok()
                    .filter(|m| m.len() > 0)
                    .and_then(|m| m.modified().ok())
                    .map(|t| t >= inicio)
                    .unwrap_or(false)
        })
        .ok_or_else(|| {
            AppError::Otro("Profile Inspector no generó el backup: no se importa el perfil".into())
        })?;
    std::fs::write(marca()?, backup.to_string_lossy().as_bytes())
        .map_err(AppError::io("registrar el backup de NVIDIA"))?;
    inspector(&["-silentImport", &nip.to_string_lossy()])
}

/// Profile Inspector no puede borrar perfiles: restaurar es importar el backup.
pub fn restaurar() -> Res<()> {
    let marca = marca()?;
    let Ok(backup) = std::fs::read_to_string(&marca) else {
        return Ok(());
    };
    inspector(&["-silentImport", backup.trim()])?;
    std::fs::remove_file(&marca).map_err(AppError::io("borrar la marca de NVIDIA"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_nvidia_tiene_modulo() {
        assert!(proveedor(Fabricante::Nvidia).is_some());
        assert!(proveedor(Fabricante::Amd).is_none());
        assert!(proveedor(Fabricante::Intel).is_none());
    }

    #[test]
    fn cada_id_del_nip_esta_marcado_unverified() {
        let x = contenido_nip();
        assert_eq!(x.matches("<SettingID>").count(), AJUSTES.len());
        assert_eq!(x.matches("UNVERIFIED: ID").count(), AJUSTES.len());
        assert!(x.contains("<SettingID>274197361</SettingID>"));
        assert!(no_verificado().len() >= AJUSTES.len());
    }
}
