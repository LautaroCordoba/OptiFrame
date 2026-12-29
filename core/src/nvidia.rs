//! Módulo NVIDIA, detrás del trait `GpuVendor`. Ajusta unos pocos valores del perfil "Fortnite" del
//! driver con NVIDIA Profile Inspector (herramienta oficial de Orbmu2k, licencia MIT, incluida
//! dentro del programa y extraída a Archivos de programa; ver THIRD_PARTY.md).
//!
//! Flujo verificado en una PC real (GTX 1050): se exporta el estado actual, se toma el perfil
//! que NVIDIA ya trae para Fortnite, se cambian solo nuestros ajustes y se vuelve a importar;
//! después se exporta otra vez para comprobar que quedaron. Restaurar es importar el mismo
//! perfil con los valores originales (los ajustes que el perfil no tenía vuelven al valor por
//! defecto del driver, porque la herramienta no puede borrarlos). Para AMD e Intel no hay
//! herramienta equivalente: no hay módulo.
use crate::error::{AppError, Res};
use crate::hardware::Fabricante;
use crate::lista_blanca::{dir_datos, dir_protegida};
use crate::processes;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const PI_EXE: &[u8] =
    include_bytes!("../../herramientas/nvidiaProfileInspector/nvidiaProfileInspector.exe");
const PI_REFERENCIA: &[u8] =
    include_bytes!("../../herramientas/nvidiaProfileInspector/Reference.xml");
const PI_CONFIG: &[u8] =
    include_bytes!("../../herramientas/nvidiaProfileInspector/nvidiaProfileInspector.exe.config");
const NOMBRE_EXE: &str = "nvidiaProfileInspector.exe";
const CARPETA: &str = "nvidia";
const MARCA: &str = "nvidia_aplicado.txt";
const RESTAURAR: &str = "restaurar.nip";
const NIP: &str = "optiframe_fortnite.nip";
/// Ejecutable del juego, en minúsculas como lo guarda el driver.
const EXE_JUEGO: &str = "fortniteclient-win64-shipping.exe";

/// (nombre, id, valor, valor por defecto del driver). Los ID y los valores salen de
/// `NvApiDriverSettings.h` (repositorio público de NVIDIA); "por defecto" es lo que se importa
/// al restaurar cuando el perfil no tenía ese ajuste.
const AJUSTES: [(&str, u32, u32, u32); 8] = [
    // PREFERRED_PSTATE_ID: PREFER_MAX = 1; por defecto OPTIMAL_POWER = 5.
    (
        "Power management mode: prefer maximum performance",
        0x1057_EB71,
        1,
        5,
    ),
    // QUALITY_ENHANCEMENTS_ID: HIGHPERFORMANCE = 0x14; QUALITY = 0.
    (
        "Texture filtering quality: high performance",
        0x00CE_2691,
        0x14,
        0,
    ),
    // VSYNCMODE_ID: FORCEOFF = 0x08416747; por defecto PASSIVE = 0x60925292.
    (
        "Vertical Sync: force off",
        0x00A8_79CF,
        0x0841_6747,
        0x6092_5292,
    ),
    // PRERENDERLIMIT_ID: 1 cuadro pre-renderizado = "Low latency mode: On"; por defecto lo
    // decide la aplicación (0). Coincide con Reflex en On del .ini del juego (sin Boost ni
    // Ultra), así el driver y el juego piden lo mismo.
    (
        "Low latency mode: On (1 frame pre-renderizado)",
        0x007B_A09E,
        1,
        0,
    ),
    // Ajustes del pack "Potato Graphics" que son valores de NVIDIA y se pueden verificar en
    // `NvApiDriverSettings.h`. Casi todos coinciden con el valor por defecto: se fijan de forma
    // explícita para que ningún otro perfil global los cambie durante la sesión.
    // AO_MODE_ID: OFF = 0 (por defecto).
    ("Ambient Occlusion: off", 0x0066_7329, 0, 0),
    // AO_MODE_ACTIVE_ID: DISABLED = 0 (por defecto).
    ("Ambient Occlusion usage: disabled", 0x0066_4339, 0, 0),
    // PS_TEXFILTER_ANISO_OPTS2_ID: OFF = 0 (por defecto).
    ("Anisotropic sample optimization: off", 0x00E7_3211, 0, 0),
    // PS_TEXFILTER_NO_NEG_LODBIAS_ID: OFF = 0 = se permite el sesgo de LOD negativo.
    ("Negative LOD bias: allow", 0x0019_BB68, 0, 0),
];

pub trait GpuVendor {
    fn nombre(&self) -> &'static str;
    /// Genera un archivo de perfil de ejemplo (no lo importa).
    fn generar_perfil(&self) -> Res<PathBuf>;
    /// Ruta de la herramienta lista para usar (extraída en la carpeta de datos).
    fn herramienta(&self) -> Option<PathBuf>;
    fn pasos_manuales(&self) -> Vec<String>;
}

/// Módulo del fabricante detectado. `None` para AMD, Intel y desconocidos.
pub fn proveedor(f: Fabricante) -> Option<Box<dyn GpuVendor>> {
    (f == Fabricante::Nvidia).then(|| Box::new(Nvidia) as Box<dyn GpuVendor>)
}

pub struct Nvidia;

// ---------------------------------------------------------------- formato .nip (puro)

/// Perfil (`<Profile>...</Profile>`) que contiene el ejecutable del juego.
fn perfil_de(texto: &str) -> Option<String> {
    let mut resto = texto;
    while let Some(i) = resto.find("<Profile>") {
        let desde = &resto[i..];
        let fin = desde.find("</Profile>")? + "</Profile>".len();
        let bloque = &desde[..fin];
        if bloque.to_lowercase().contains(EXE_JUEGO) {
            return Some(bloque.to_string());
        }
        resto = &desde[fin..];
    }
    None
}

/// Perfil mínimo, para cuando el driver no tiene ninguno para Fortnite.
fn perfil_nuevo() -> String {
    format!(
        "<Profile>\r\n    <ProfileName>Fortnite</ProfileName>\r\n    <Executeables>\r\n      \
         <string>{EXE_JUEGO}</string>\r\n    </Executeables>\r\n    <Settings />\r\n  </Profile>"
    )
}

fn marca_id(id: u32) -> String {
    format!("<SettingID>{id}</SettingID>")
}

/// Valor de un ajuste del perfil, si lo tiene.
fn valor_de(bloque: &str, id: u32) -> Option<u32> {
    let desde = &bloque[bloque.find(&marca_id(id))? + marca_id(id).len()..];
    let ini = desde.find("<SettingValue>")? + "<SettingValue>".len();
    let fin = desde[ini..].find("</SettingValue>")?;
    desde[ini..ini + fin].trim().parse().ok()
}

/// El perfil con los ajustes cambiados (o agregados). Lo demás queda exactamente igual.
fn parchear(bloque: &str, cambios: &[(u32, u32)]) -> String {
    let mut b = bloque.to_string();
    for (id, valor) in cambios {
        let marca = marca_id(*id);
        if let Some(i) = b.find(&marca) {
            let desde = i + marca.len();
            if let Some(ini) = b[desde..].find("<SettingValue>") {
                let ini = desde + ini + "<SettingValue>".len();
                if let Some(fin) = b[ini..].find("</SettingValue>") {
                    b.replace_range(ini..ini + fin, &valor.to_string());
                    continue;
                }
            }
        }
        let nuevo = format!(
            "      <ProfileSetting>\r\n        <SettingNameInfo />\r\n        {marca}\r\n        \
             <SettingValue>{valor}</SettingValue>\r\n        <ValueType>Dword</ValueType>\r\n      \
             </ProfileSetting>\r\n    "
        );
        if b.contains("<Settings />") {
            b = b.replacen(
                "<Settings />",
                &format!("<Settings>\r\n{nuevo}</Settings>"),
                1,
            );
        } else {
            b = b.replacen("</Settings>", &format!("{nuevo}</Settings>"), 1);
        }
    }
    b
}

/// Archivo .nip con un solo perfil, como lo exporta la herramienta: UTF-8 con BOM.
fn armar_nip(bloque: &str) -> Vec<u8> {
    let mut v = vec![0xEF, 0xBB, 0xBF];
    v.extend(
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n<ArrayOfProfile>\r\n  {bloque}\r\n</ArrayOfProfile>"
        )
        .into_bytes(),
    );
    v
}

/// Lee un .nip exportado (UTF-8 con BOM o UTF-16).
fn leer_nip(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
}

fn cambios_nuestros() -> Vec<(u32, u32)> {
    AJUSTES.iter().map(|(_, id, v, _)| (*id, *v)).collect()
}

/// Contenido de un perfil de ejemplo con nuestros ajustes (para importar a mano).
pub fn contenido_nip() -> String {
    String::from_utf8_lossy(&armar_nip(&parchear(&perfil_nuevo(), &cambios_nuestros())))
        .trim_start_matches('\u{feff}')
        .to_string()
}

// ---------------------------------------------------------------- herramienta

/// Extrae la herramienta (si falta o no es idéntica) y devuelve la carpeta. Va en Archivos
/// de programa porque se ejecuta como administrador: nadie sin permisos debe poder cambiarla.
fn preparar() -> Res<PathBuf> {
    let dir = dir_protegida()?.join(CARPETA);
    std::fs::create_dir_all(&dir)
        .map_err(AppError::io("crear la carpeta de la herramienta de NVIDIA"))?;
    for (nombre, bytes) in [
        (NOMBRE_EXE, PI_EXE),
        ("Reference.xml", PI_REFERENCIA),
        ("nvidiaProfileInspector.exe.config", PI_CONFIG),
    ] {
        let ruta = dir.join(nombre);
        if std::fs::read(&ruta).ok().as_deref() != Some(bytes) {
            std::fs::write(&ruta, bytes)
                .map_err(AppError::io("extraer la herramienta de NVIDIA"))?;
        }
    }
    Ok(dir)
}

fn ejecutar(args: &[&str]) -> Res<()> {
    let dir = preparar()?;
    let exe = dir.join(NOMBRE_EXE);
    match processes::ejecutar_en(
        Some(&dir),
        &exe.to_string_lossy(),
        args,
        Duration::from_secs(60),
    )? {
        (Some(0), _) => Ok(()),
        (codigo, _) => Err(AppError::Otro(format!(
            "NVIDIA Profile Inspector terminó con el código {codigo:?}"
        ))),
    }
}

/// Exporta los perfiles personalizados y devuelve el texto del .nip que se generó.
fn exportar() -> Res<String> {
    let dir = preparar()?;
    let inicio = SystemTime::now();
    ejecutar(&["-exportCustomized"])?;
    let nuevo = std::fs::read_dir(&dir)
        .map_err(AppError::io("buscar la exportación de NVIDIA"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("CustomProfiles_") && n.ends_with(".nip"))
        })
        .filter(|p| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= inicio)
        })
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .ok_or_else(|| {
            AppError::Otro("la herramienta de NVIDIA no generó la exportación".into())
        })?;
    let bytes = std::fs::read(&nuevo).map_err(AppError::io("leer la exportación de NVIDIA"))?;
    // Las exportaciones de comprobación no se acumulan.
    let _ = std::fs::remove_file(&nuevo);
    Ok(leer_nip(&bytes))
}

impl GpuVendor for Nvidia {
    fn nombre(&self) -> &'static str {
        "NVIDIA"
    }

    fn generar_perfil(&self) -> Res<PathBuf> {
        let ruta = dir_datos()?.join(NIP);
        std::fs::write(
            &ruta,
            armar_nip(&parchear(&perfil_nuevo(), &cambios_nuestros())),
        )
        .map_err(AppError::io("escribir el perfil .nip"))?;
        Ok(ruta)
    }

    fn herramienta(&self) -> Option<PathBuf> {
        preparar().ok().map(|d| d.join(NOMBRE_EXE))
    }

    fn pasos_manuales(&self) -> Vec<String> {
        vec![
            "En el juego: NVIDIA Reflex Low Latency en On (si no aparece en el menú con tu tarjeta, no está disponible).".into(),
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

/// Aplica los ajustes al perfil de Fortnite del driver y comprueba que quedaron. Antes de
/// importar deja guardado el archivo que lo restaura; si la comprobación falla, restaura.
pub fn aplicar() -> Res<()> {
    let dir = preparar()?;
    let actual = exportar()?;
    let bloque = perfil_de(&actual).unwrap_or_else(perfil_nuevo);
    // Lo que hay que importar para volver atrás: el valor original de cada ajuste, o el valor
    // por defecto si el perfil no lo tenía.
    let volver: Vec<(u32, u32)> = AJUSTES
        .iter()
        .map(|(_, id, _, defecto)| (*id, valor_de(&bloque, *id).unwrap_or(*defecto)))
        .collect();
    let restaurar_nip = dir.join(RESTAURAR);
    std::fs::write(&restaurar_nip, armar_nip(&parchear(&bloque, &volver)))
        .map_err(AppError::io("guardar el archivo para restaurar NVIDIA"))?;
    std::fs::write(marca()?, "").map_err(AppError::io("registrar el respaldo de NVIDIA"))?;
    let aplicar_nip = dir.join("aplicar.nip");
    std::fs::write(
        &aplicar_nip,
        armar_nip(&parchear(&bloque, &cambios_nuestros())),
    )
    .map_err(AppError::io("escribir el perfil de NVIDIA"))?;
    ejecutar(&["-silentImport", &aplicar_nip.to_string_lossy()])?;
    // Lectura posterior: si no quedó como se pidió, se revierte.
    let despues = exportar().ok().and_then(|t| perfil_de(&t));
    let ok = despues.is_some_and(|d| {
        AJUSTES
            .iter()
            .all(|(_, id, v, _)| valor_de(&d, *id) == Some(*v))
    });
    if ok {
        Ok(())
    } else {
        let _ = restaurar();
        Err(AppError::Otro(
            "el driver no tomó el perfil de NVIDIA: se restauró el estado anterior".into(),
        ))
    }
}

/// Importa el perfil con los valores originales.
pub fn restaurar() -> Res<()> {
    let marca = marca()?;
    if !marca.is_file() {
        return Ok(());
    }
    let mut archivo = preparar()?.join(RESTAURAR);
    if !archivo.is_file() {
        // Aplicado con la versión 0.1.0, que lo guardaba en la carpeta de datos.
        archivo = dir_datos()?.join(CARPETA).join(RESTAURAR);
    }
    ejecutar(&["-silentImport", &archivo.to_string_lossy()])?;
    std::fs::remove_file(&marca).map_err(AppError::io("borrar la marca de NVIDIA"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Perfil con el formato real que exporta la herramienta (valores de ejemplo).
    const EXPORT: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n<ArrayOfProfile>\r\n  \
<Profile>\r\n    <ProfileName>Otro</ProfileName>\r\n    <Executeables><string>otro.exe</string></Executeables>\r\n    <Settings />\r\n  </Profile>\r\n  \
<Profile>\r\n    <ProfileName>Fortnite</ProfileName>\r\n    <Executeables>\r\n      <string>fortniteclient-win64-shipping.exe</string>\r\n    </Executeables>\r\n    <Settings>\r\n      \
<ProfileSetting>\r\n        <SettingNameInfo />\r\n        <SettingID>13510289</SettingID>\r\n        <SettingValue>0</SettingValue>\r\n        <ValueType>Dword</ValueType>\r\n      </ProfileSetting>\r\n      \
<ProfileSetting>\r\n        <SettingNameInfo />\r\n        <SettingID>100</SettingID>\r\n        <SettingValue>7</SettingValue>\r\n        <ValueType>Dword</ValueType>\r\n      </ProfileSetting>\r\n    \
</Settings>\r\n  </Profile>\r\n</ArrayOfProfile>";

    #[test]
    fn solo_nvidia_tiene_modulo() {
        assert!(proveedor(Fabricante::Nvidia).is_some());
        assert!(proveedor(Fabricante::Amd).is_none());
        assert!(proveedor(Fabricante::Intel).is_none());
    }

    #[test]
    fn encuentra_el_perfil_de_fortnite_entre_varios() {
        let p = perfil_de(EXPORT).unwrap();
        assert!(p.contains("<ProfileName>Fortnite</ProfileName>") && !p.contains("otro.exe"));
        assert!(perfil_de("<ArrayOfProfile></ArrayOfProfile>").is_none());
    }

    #[test]
    fn cambia_lo_que_existe_y_agrega_lo_que_falta_sin_tocar_el_resto() {
        let p = perfil_de(EXPORT).unwrap();
        let nuevo = parchear(&p, &cambios_nuestros());
        assert_eq!(
            valor_de(&nuevo, 0x00CE_2691),
            Some(0x14),
            "existía: se cambia"
        );
        assert_eq!(valor_de(&nuevo, 0x1057_EB71), Some(1), "faltaba: se agrega");
        assert_eq!(valor_de(&nuevo, 0x00A8_79CF), Some(0x0841_6747));
        assert_eq!(valor_de(&nuevo, 99), None);
        // El ajuste ajeno del perfil sigue igual.
        assert_eq!(valor_de(&nuevo, 100), Some(7));
        // Los nuestros más el ajeno del perfil.
        assert_eq!(nuevo.matches("<ProfileSetting>").count(), AJUSTES.len() + 1);
    }

    #[test]
    fn restaurar_devuelve_originales_y_defectos() {
        let p = perfil_de(EXPORT).unwrap();
        let volver: Vec<(u32, u32)> = AJUSTES
            .iter()
            .map(|(_, id, _, defecto)| (*id, valor_de(&p, *id).unwrap_or(*defecto)))
            .collect();
        let r = parchear(&parchear(&p, &cambios_nuestros()), &volver);
        assert_eq!(valor_de(&r, 0x00CE_2691), Some(0), "el original");
        assert_eq!(valor_de(&r, 0x1057_EB71), Some(5), "el defecto del driver");
        assert_eq!(valor_de(&r, 0x00A8_79CF), Some(0x6092_5292));
    }

    #[test]
    fn perfil_nuevo_se_puede_parchear_y_el_nip_lleva_bom() {
        let nip = armar_nip(&parchear(&perfil_nuevo(), &cambios_nuestros()));
        assert_eq!(&nip[..3], &[0xEF, 0xBB, 0xBF]);
        let texto = leer_nip(&nip);
        assert!(texto.contains("<Settings>") && !texto.contains("<Settings />"));
        assert_eq!(texto.matches("<SettingID>").count(), AJUSTES.len());
        assert!(contenido_nip().contains("<SettingID>274197361</SettingID>"));
    }

    #[test]
    fn lee_exportaciones_en_utf8_y_en_utf16() {
        assert!(leer_nip(EXPORT.as_bytes()).starts_with("<?xml"));
        let mut u16b = vec![0xFF, 0xFE];
        u16b.extend("<a>ñ</a>".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(leer_nip(&u16b), "<a>ñ</a>");
    }

    #[test]
    fn los_id_coinciden_con_el_archivo_de_nvidia() {
        let id = |n: &str| AJUSTES.iter().find(|a| a.0.starts_with(n)).unwrap();
        assert_eq!((id("Power").1, id("Power").2), (0x1057_EB71, 1));
        assert_eq!((id("Texture").1, id("Texture").2), (0x00CE_2691, 20));
        assert_eq!(
            (id("Vertical").1, id("Vertical").2),
            (0x00A8_79CF, 138_504_007)
        );
        assert_eq!((id("Low").1, id("Low").2), (0x007B_A09E, 1));
        assert_eq!((id("Negative").1, id("Negative").2), (0x0019_BB68, 0));
    }

    /// Prueba manual en una PC con NVIDIA y Fortnite cerrado: aplica, comprueba y restaura de
    /// verdad con la herramienta incluida. `cargo test -p optiframe-core ciclo_real -- --ignored`.
    #[test]
    #[ignore]
    fn ciclo_real_aplica_y_restaura() {
        let antes = perfil_de(&exportar().unwrap()).unwrap_or_else(perfil_nuevo);
        aplicar().unwrap();
        assert!(aplicado().unwrap());
        let en_sesion = perfil_de(&exportar().unwrap()).unwrap();
        for (_, id, v, _) in AJUSTES {
            assert_eq!(valor_de(&en_sesion, id), Some(v));
        }
        restaurar().unwrap();
        assert!(!aplicado().unwrap());
        let despues = perfil_de(&exportar().unwrap()).unwrap();
        for (_, id, _, defecto) in AJUSTES {
            assert_eq!(
                valor_de(&despues, id),
                Some(valor_de(&antes, id).unwrap_or(defecto))
            );
        }
    }
}
