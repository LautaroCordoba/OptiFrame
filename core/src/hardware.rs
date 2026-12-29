//! Ficha de sistema: se arma sola al iniciar, sin intervención del usuario y sin
//! identificadores únicos (nada de números de serie ni nombres de equipo).
use crate::error::Res;
use crate::lista_blanca::{
    ancho, reg_leer, reg_leer_texto, verificar_archivo, Acceso, REG_CPU, REG_GPU,
};
use crate::{lista_blanca, power};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR,
    IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetSystemFirmwareTable, GlobalMemoryStatusEx,
    RelationProcessorCore, MEMORYSTATUSEX, OSVERSIONINFOW,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

const GPUS: &str = include_str!("../../datos/gpus.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fabricante {
    Nvidia,
    Amd,
    Intel,
    Otro,
}

impl Fabricante {
    pub fn texto(self) -> &'static str {
        match self {
            Fabricante::Nvidia => "nvidia",
            Fabricante::Amd => "amd",
            Fabricante::Intel => "intel",
            Fabricante::Otro => "otro",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disco {
    Ssd,
    Hdd,
    NoDeterminado,
}

impl Disco {
    pub fn texto(self) -> &'static str {
        match self {
            Disco::Ssd => "ssd",
            Disco::Hdd => "hdd",
            Disco::NoDeterminado => "no determinado",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ficha {
    pub cpu_modelo: String,
    pub nucleos: u32,
    pub hilos: u32,
    pub gpu_modelo: String,
    pub gpu_fabricante: Fabricante,
    pub vram_mb: Option<u64>,
    /// `None` = modelo fuera de la tabla = hardware no validado.
    pub gpu_generacion: Option<String>,
    pub ram_mb: u64,
    /// Cantidad de módulos de memoria; `None` = no determinado.
    pub ram_modulos: Option<u32>,
    pub disco_juego: Disco,
    pub windows: String,
    pub plan_energia: String,
    /// Frecuencia de actualización del monitor principal en Hz (0 = no determinada).
    pub hz: u32,
}

impl Ficha {
    /// Detecta todo. Lo que no se puede leer queda como "no determinado", nunca inventado.
    pub fn detectar(carpeta_juego: Option<&Path>) -> Ficha {
        let (gpu_modelo, gpu_fabricante, vram_mb) = gpu();
        Ficha {
            cpu_modelo: reg_leer_texto(REG_CPU, "ProcessorNameString")
                .ok()
                .flatten()
                .unwrap_or_else(|| "no determinado".into()),
            nucleos: nucleos(),
            hilos: std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(0),
            gpu_generacion: generacion_gpu(&gpu_modelo, GPUS),
            gpu_modelo,
            gpu_fabricante,
            vram_mb,
            ram_mb: memoria().0,
            ram_modulos: modulos_ram(),
            disco_juego: carpeta_juego
                .map(tipo_disco)
                .unwrap_or(Disco::NoDeterminado),
            windows: version_windows(),
            plan_energia: power::plan_activo().unwrap_or_default(),
            hz: frecuencia_pantalla(),
        }
    }

    /// Pares etiqueta/valor para mostrar y exportar. Sin datos personales.
    pub fn pares(&self) -> Vec<(String, String)> {
        let nd = || "no determinado".to_string();
        let canales = match self.ram_modulos {
            Some(1) => "1 módulo (un solo canal)".to_string(),
            Some(n) => format!("{n} módulos (canales no determinados)"),
            None => "módulos no determinados".into(),
        };
        vec![
            (
                "Procesador".into(),
                format!(
                    "{} ({} núcleos, {} hilos)",
                    self.cpu_modelo, self.nucleos, self.hilos
                ),
            ),
            (
                "Tarjeta de video".into(),
                format!(
                    "{} ({}, generación {})",
                    self.gpu_modelo,
                    self.vram_mb.map(|v| format!("{v} MB")).unwrap_or_else(nd),
                    self.gpu_generacion
                        .clone()
                        .unwrap_or_else(|| "desconocida".into())
                ),
            ),
            ("Memoria".into(), format!("{} MB, {canales}", self.ram_mb)),
            (
                "Disco del juego".into(),
                self.disco_juego.texto().to_string(),
            ),
            ("Windows".into(), self.windows.clone()),
            (
                "Plan de energía".into(),
                power::nombre_largo(&self.plan_energia),
            ),
        ]
    }
}

/// Núcleos físicos, contando registros RelationProcessorCore.
fn nucleos() -> u32 {
    let mut tam = 0u32;
    // SAFETY: primera llamada pide el tamaño; la segunda llena un búfer de ese tamaño.
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut tam);
        if tam == 0 {
            return 0;
        }
        let mut buf = vec![0u8; tam as usize];
        if GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            buf.as_mut_ptr() as *mut _,
            &mut tam,
        ) == 0
        {
            return 0;
        }
        // Cada registro empieza con Relationship (u32) y Size (u32).
        let (mut pos, mut n) = (0usize, 0u32);
        while pos + 8 <= tam as usize {
            let largo = u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]])
                as usize;
            if largo == 0 {
                break;
            }
            n += 1;
            pos += largo;
        }
        n
    }
}

/// (RAM total, RAM libre) en MB.
pub fn memoria() -> (u64, u64) {
    // SAFETY: struct plano con su tamaño.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 {
            return (0, 0);
        }
        (
            m.ullTotalPhys / (1024 * 1024),
            m.ullAvailPhys / (1024 * 1024),
        )
    }
}

/// No hay API simple para los canales: se cuentan los módulos en la tabla SMBIOS del equipo.
fn modulos_ram() -> Option<u32> {
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    // SAFETY: la primera llamada solo devuelve el tamaño; la segunda escribe en `buf`.
    let buf = unsafe {
        let n = GetSystemFirmwareTable(RSMB, 0, null_mut(), 0);
        let mut buf = vec![0u8; n as usize];
        if n == 0 || GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr(), n) != n {
            return None;
        }
        buf
    };
    // Los primeros 8 bytes son la cabecera de Windows.
    Some(contar_modulos(buf.get(8..)?)).filter(|n| *n > 0)
}

/// Estructuras de tipo 17 (ranura de memoria) con un módulo puesto. Cada estructura es
/// `tipo, largo, datos` y después sus textos, terminados en dos ceros.
fn contar_modulos(tabla: &[u8]) -> u32 {
    let (mut i, mut n) = (0, 0);
    while i + 4 <= tabla.len() {
        let (tipo, largo) = (tabla[i], tabla[i + 1] as usize);
        if tipo == 127 || largo < 4 {
            break;
        }
        // Tamaño del módulo en el byte 12; 0 = ranura vacía.
        if tipo == 17 && largo >= 14 && tabla.get(i + 12..i + 14).is_some_and(|t| t != [0, 0]) {
            n += 1;
        }
        i += largo;
        while i + 1 < tabla.len() && (tabla[i], tabla[i + 1]) != (0, 0) {
            i += 1;
        }
        i += 2;
    }
    n
}

/// GPU principal: entre los adaptadores del registro, el de más memoria de video.
fn gpu() -> (String, Fabricante, Option<u64>) {
    let mut mejor: Option<(String, Fabricante, Option<u64>)> = None;
    for i in 0..16 {
        let sub = format!(r"{REG_GPU}\{i:04}");
        let Ok(Some(modelo)) = reg_leer_texto(&sub, "DriverDesc") else {
            continue;
        };
        let id = reg_leer_texto(&sub, "MatchingDeviceId")
            .ok()
            .flatten()
            .unwrap_or_default()
            .to_lowercase();
        let fabricante = if id.contains("ven_10de") {
            Fabricante::Nvidia
        } else if id.contains("ven_1002") {
            Fabricante::Amd
        } else if id.contains("ven_8086") {
            Fabricante::Intel
        } else {
            Fabricante::Otro
        };
        let vram = reg_leer(&sub, "HardwareInformation.qwMemorySize")
            .ok()
            .flatten()
            .filter(|b| b.len() >= 8)
            .map(|b| {
                u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) / (1024 * 1024)
            });
        if mejor.as_ref().map(|m| vram > m.2).unwrap_or(true) {
            mejor = Some((modelo, fabricante, vram));
        }
    }
    mejor.unwrap_or_else(|| ("no determinado".into(), Fabricante::Otro, None))
}

/// Generación según la tabla de datos (no hay comparaciones de modelos en el código).
pub fn generacion_gpu(modelo: &str, tabla: &str) -> Option<String> {
    let modelo = modelo.to_lowercase();
    tabla
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('|'))
        .find(|(patron, _)| modelo.contains(&patron.trim().to_lowercase()))
        .map(|(_, generacion)| generacion.trim().to_string())
}

/// Tipo de disco del volumen donde está `ruta` (penalización de búsqueda = disco mecánico).
fn tipo_disco(ruta: &Path) -> Disco {
    let texto = ruta.to_string_lossy();
    let mut letras = texto.chars();
    let (Some(letra), Some(':')) = (letras.next(), letras.next()) else {
        return Disco::NoDeterminado;
    };
    if !letra.is_ascii_alphabetic() {
        return Disco::NoDeterminado;
    }
    // SAFETY: el volumen se abre sin acceso de lectura ni escritura (solo consulta) y se cierra.
    unsafe {
        let h = CreateFileW(
            ancho(&format!(r"\\.\{letra}:")).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Disco::NoDeterminado;
        }
        let consulta = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut desc: DEVICE_SEEK_PENALTY_DESCRIPTOR = std::mem::zeroed();
        let mut n = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &consulta as *const _ as *const _,
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            &mut desc as *mut _ as *mut _,
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            &mut n,
            null_mut(),
        );
        CloseHandle(h);
        match (ok != 0, desc.IncursSeekPenalty != 0) {
            (false, _) => Disco::NoDeterminado,
            (true, true) => Disco::Hdd,
            (true, false) => Disco::Ssd,
        }
    }
}

fn version_windows() -> String {
    // SAFETY: struct plano con su tamaño; RtlGetVersion no miente por compatibilidad.
    unsafe {
        let mut v: OSVERSIONINFOW = std::mem::zeroed();
        v.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        if RtlGetVersion(&mut v) != 0 {
            return "no determinado".into();
        }
        // Windows 11 informa 10.0 con compilación 22000 o superior.
        let nombre = if v.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        format!(
            "{nombre} ({}.{}.{})",
            v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber
        )
    }
}

/// Extrae el valor de texto de `"clave": "valor"` en un JSON. `None` ante cualquier
/// escape que no sea `\\`, `\"` o `\/` (formato inesperado: no se adivina).
fn json_texto(json: &str, clave: &str) -> Option<String> {
    let resto = &json[json.find(&format!("\"{clave}\""))? + clave.len() + 2..];
    let resto = resto
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let mut o = String::new();
    let mut it = resto.chars();
    loop {
        match it.next()? {
            '"' => return Some(o),
            '\\' => match it.next()? {
                c @ ('\\' | '"' | '/') => o.push(c),
                _ => return None,
            },
            c => o.push(c),
        }
    }
}

/// Frecuencia de actualización del monitor principal, en Hz. 0 si no se pudo leer.
fn frecuencia_pantalla() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    };
    // SAFETY: DEVMODEW es un struct plano; `dmSize` se completa antes de la llamada.
    let hz = unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) != 0 {
            dm.dmDisplayFrequency
        } else {
            0
        }
    };
    // 0 y 1 significan "frecuencia por defecto del hardware": no es un dato.
    if hz > 1 {
        hz
    } else {
        0
    }
}

/// Carpeta de instalación de Fortnite según un manifiesto del Epic Games Launcher.
pub fn instalacion_en_manifiesto(json: &str) -> Option<PathBuf> {
    (json_texto(json, "AppName")? == "Fortnite")
        .then(|| json_texto(json, "InstallLocation"))?
        .map(PathBuf::from)
}

/// Carpetas donde Epic suele instalar, relativas a la raíz de cada unidad.
const UBICACIONES: [&str; 5] = [
    r"Program Files\Epic Games\Fortnite",
    r"Program Files (x86)\Epic Games\Fortnite",
    r"Epic Games\Fortnite",
    r"Games\Epic Games\Fortnite",
    r"Juegos\Epic Games\Fortnite",
];

/// ¿La carpeta parece una instalación de Fortnite?
fn es_instalacion(c: &Path) -> bool {
    c.join("FortniteGame").is_dir()
}

/// Busca Fortnite en las ubicaciones habituales de cada unidad.
pub fn buscar_en_raices(raices: &[PathBuf]) -> Option<PathBuf> {
    raices
        .iter()
        .flat_map(|r| UBICACIONES.iter().map(move |u| r.join(u)))
        .find(|c| es_instalacion(c))
}

/// Raíces de los discos fijos (C:\, D:\…). Los USB, de red y ópticos no se miran.
fn raices_de_unidades() -> Vec<PathBuf> {
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: solo consulta la máscara de unidades y su tipo.
    unsafe {
        let mascara = GetLogicalDrives();
        (0..26u8)
            .filter(|i| mascara & (1 << i) != 0)
            .map(|i| format!("{}:\\", (b'A' + i) as char))
            .filter(|r| GetDriveTypeW(ancho(r).as_ptr()) == DRIVE_FIXED)
            .map(PathBuf::from)
            .collect()
    }
}

/// Las instalaciones que lista Epic en `LauncherInstalled.dat` (un objeto por juego).
pub fn instalacion_en_lista(json: &str) -> Option<PathBuf> {
    json.split('{')
        .find_map(|trozo| instalacion_en_manifiesto(&format!("{{{trozo}")))
}

/// Dónde está instalado Fortnite en ESTA PC. Se prueba, en orden:
/// 1. la lista de instalaciones de Epic (`LauncherInstalled.dat`),
/// 2. los manifiestos del launcher,
/// 3. las ubicaciones habituales en todos los discos fijos.
///
/// `None` = no se encontró: quien llama le pide la ruta al usuario. Solo se usa para saber
/// el tipo de disco, así que no encontrarlo no impide optimizar.
pub fn carpeta_fortnite() -> Res<Option<PathBuf>> {
    let epic = lista_blanca::dir_epic()?;
    let existente = |c: PathBuf| es_instalacion(&c).then_some(c);

    let lista = epic.join(r"UnrealEngineLauncher\LauncherInstalled.dat");
    if lista.is_file() {
        verificar_archivo(&lista, Acceso::Leer)?;
        if let Some(c) = std::fs::read_to_string(&lista)
            .ok()
            .and_then(|j| instalacion_en_lista(&j))
            .and_then(existente)
        {
            return Ok(Some(c));
        }
    }
    if let Ok(entradas) = std::fs::read_dir(epic.join(r"EpicGamesLauncher\Data\Manifests")) {
        for ruta in entradas.filter_map(|e| e.ok()).map(|e| e.path()) {
            if ruta.extension().map(|x| x.eq_ignore_ascii_case("item")) != Some(true) {
                continue;
            }
            verificar_archivo(&ruta, Acceso::Leer)?;
            if let Some(c) = std::fs::read_to_string(&ruta)
                .ok()
                .and_then(|j| instalacion_en_manifiesto(&j))
                .and_then(existente)
            {
                return Ok(Some(c));
            }
        }
    }
    Ok(buscar_en_raices(&raices_de_unidades()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn cuenta_solo_las_ranuras_con_modulo() {
        let ranura = |tamano: u16| {
            let mut b = vec![17u8, 14, 0, 0];
            b.resize(12, 0);
            b.extend(tamano.to_le_bytes());
            b.extend(b"DIMM\0\0");
            b
        };
        // Otra estructura sin textos, dos módulos, una ranura vacía y el fin de tabla.
        let mut tabla = vec![1u8, 4, 0, 0, 0, 0];
        tabla.extend([ranura(8192), ranura(0), ranura(8192)].concat());
        tabla.extend([127, 4, 0, 0, 0, 0]);
        assert_eq!(contar_modulos(&tabla), 2);
        assert_eq!(contar_modulos(&[17, 14, 0]), 0);
    }

    pub fn ficha_i3_1050() -> Ficha {
        Ficha {
            cpu_modelo: "Intel(R) Core(TM) i3-7100 CPU @ 3.90GHz".into(),
            nucleos: 2,
            hilos: 4,
            gpu_modelo: "NVIDIA GeForce GTX 1050".into(),
            gpu_fabricante: Fabricante::Nvidia,
            vram_mb: Some(2048),
            gpu_generacion: Some("pascal".into()),
            ram_mb: 8192,
            ram_modulos: Some(1),
            disco_juego: Disco::Hdd,
            windows: "Windows 10 (10.0.19045)".into(),
            plan_energia: "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
            hz: 60,
        }
    }

    pub fn ficha_desconocida() -> Ficha {
        Ficha {
            cpu_modelo: "CPU Rara 9000".into(),
            nucleos: 16,
            hilos: 32,
            gpu_modelo: "Tarjeta Misteriosa X".into(),
            gpu_fabricante: Fabricante::Otro,
            vram_mb: None,
            gpu_generacion: None,
            ram_mb: 65536,
            ram_modulos: None,
            disco_juego: Disco::NoDeterminado,
            windows: "Windows 11 (10.0.26100)".into(),
            plan_energia: String::new(),
            hz: 0,
        }
    }

    #[test]
    fn generacion_sale_de_la_tabla() {
        assert_eq!(
            generacion_gpu("NVIDIA GeForce GTX 1050", GPUS).as_deref(),
            Some("pascal")
        );
        assert_eq!(
            generacion_gpu("NVIDIA GeForce RTX 3060", GPUS).as_deref(),
            Some("ampere")
        );
        assert_eq!(generacion_gpu("Tarjeta Misteriosa X", GPUS), None);
    }

    #[test]
    fn manifiesto_de_epic() {
        let json = r#"{ "FormatVersion": 0, "AppName": "Fortnite", "InstallLocation": "D:\\Juegos\\Fortnite" }"#;
        assert_eq!(
            instalacion_en_manifiesto(json),
            Some(PathBuf::from(r"D:\Juegos\Fortnite"))
        );
        let otro = r#"{ "AppName": "OtroJuego", "InstallLocation": "D:\\Otro" }"#;
        assert_eq!(instalacion_en_manifiesto(otro), None);
        // Formato inesperado: no se adivina.
        assert_eq!(
            instalacion_en_manifiesto(r#"{ "AppName": "Fortnite" }"#),
            None
        );
        assert_eq!(instalacion_en_manifiesto("no es json"), None);
    }

    #[test]
    fn la_lista_de_epic_puede_tener_varios_juegos_o_estar_vacia() {
        // Como en una PC real: Fortnite no es el primero de la lista.
        let lista = r#"{ "InstallationList": [
            { "InstallLocation": "E:\\Otro", "AppName": "OtroJuego" },
            { "InstallLocation": "F:\\Epic\\Fortnite", "AppName": "Fortnite" } ] }"#;
        assert_eq!(
            instalacion_en_lista(lista),
            Some(PathBuf::from(r"F:\Epic\Fortnite"))
        );
        // Lista vacía (pasa en versiones nuevas del launcher): se sigue con otra fuente.
        assert_eq!(instalacion_en_lista(r#"{ "InstallationList": [] }"#), None);
    }

    #[test]
    fn encuentra_fortnite_en_cualquier_disco() {
        let base = std::env::temp_dir().join(format!("optiframe-test-{}-epic", std::process::id()));
        let (c, d) = (base.join("C"), base.join("D"));
        std::fs::create_dir_all(c.join(r"Program Files\Epic Games")).unwrap();
        // Instalado en el disco D, en una carpeta propia.
        std::fs::create_dir_all(d.join(r"Games\Epic Games\Fortnite\FortniteGame")).unwrap();
        assert_eq!(
            buscar_en_raices(&[c.clone(), d.clone()]),
            Some(d.join(r"Games\Epic Games\Fortnite"))
        );
        // Una carpeta "Fortnite" sin el juego adentro no cuenta.
        std::fs::create_dir_all(c.join(r"Program Files\Epic Games\Fortnite")).unwrap();
        assert_eq!(
            buscar_en_raices(std::slice::from_ref(&c)),
            None,
            "sin FortniteGame no es una instalación"
        );
        assert_eq!(buscar_en_raices(&[]), None);
    }

    #[test]
    fn las_unidades_fijas_incluyen_al_menos_la_del_sistema() {
        assert!(!raices_de_unidades().is_empty());
    }

    #[test]
    fn la_ficha_real_se_arma_sin_fallar() {
        let f = Ficha::detectar(Some(Path::new(r"C:\")));
        assert!(f.hilos >= 1 && f.ram_mb > 0);
        assert_eq!(f.pares().len(), 6);
    }
}
