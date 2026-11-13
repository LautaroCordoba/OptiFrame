//! GameUserSettings.ini: parser línea a línea que conserva comentarios, orden, saltos
//! de línea (CRLF/LF), BOM y codificación. Solo reemplaza el valor de claves existentes.
use crate::error::{AppError, Res};
use crate::lista_blanca::{verificar_archivo, Acceso};
use crate::session::Evidencia;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Tabla de claves conocidas, versionada como archivo de datos.
const TABLA: &str = include_str!("../../datos/claves_ini.txt");

/// Clave que indica el modo de renderizado. Valor "es31" observado en una PC con el Modo
/// Rendimiento elegido desde el juego (ver docs/NO_VERIFICADO.md: falta el contraste con
/// el modo desactivado). Solo se LEE: activarlo por .ini no está implementado.
const SECCION_MODO: &str = "D3DRHIPreference";
const CLAVE_MODO: &str = "PreferredFeatureLevel";
const VALOR_RENDIMIENTO: &str = "es31";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codif {
    Utf8,
    Utf8Bom,
    Utf16Le,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Linea {
    texto: String,
    /// Terminador original: "\r\n", "\n" o "" (última línea sin salto).
    fin: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ini {
    codif: Codif,
    lineas: Vec<Linea>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoRendimiento {
    Activo,
    Inactivo,
    /// La clave no está en el archivo: no se puede afirmar nada.
    Desconocido,
}

impl Ini {
    pub fn parsear(bytes: &[u8]) -> Res<Ini> {
        let (codif, texto) = if let Some(resto) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            (Codif::Utf8Bom, String::from_utf8(resto.to_vec()).ok())
        } else if let Some(resto) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            let u: Vec<u16> = resto
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            (
                Codif::Utf16Le,
                (resto.len() % 2 == 0)
                    .then(|| String::from_utf16(&u).ok())
                    .flatten(),
            )
        } else {
            (Codif::Utf8, String::from_utf8(bytes.to_vec()).ok())
        };
        // Ante una codificación que no entendemos no se toca el archivo.
        let texto =
            texto.ok_or_else(|| AppError::Formato("codificación del .ini no reconocida".into()))?;

        let mut lineas = Vec::new();
        let mut resto = texto.as_str();
        while !resto.is_empty() {
            match resto.find('\n') {
                Some(i) => {
                    let (t, fin) = match resto[..i].strip_suffix('\r') {
                        Some(t) => (t, "\r\n"),
                        None => (&resto[..i], "\n"),
                    };
                    lineas.push(Linea {
                        texto: t.to_string(),
                        fin,
                    });
                    resto = &resto[i + 1..];
                }
                None => {
                    lineas.push(Linea {
                        texto: resto.to_string(),
                        fin: "",
                    });
                    break;
                }
            }
        }
        Ok(Ini { codif, lineas })
    }

    /// Devuelve los bytes del archivo; sin cambios es idéntico al original.
    pub fn serializar(&self) -> Vec<u8> {
        let texto: String = self
            .lineas
            .iter()
            .flat_map(|l| [l.texto.as_str(), l.fin])
            .collect();
        match self.codif {
            Codif::Utf8 => texto.into_bytes(),
            Codif::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], texto.as_bytes()].concat(),
            Codif::Utf16Le => {
                let mut b = vec![0xFF, 0xFE];
                b.extend(texto.encode_utf16().flat_map(u16::to_le_bytes));
                b
            }
        }
    }

    /// Índice de la línea y posición del '=' de una clave. `None` si la sección o la
    /// clave no existen, o si la clave está repetida (ambiguo: no se toca).
    fn buscar(&self, seccion: &str, clave: &str) -> Option<(usize, usize)> {
        let mut en_seccion = false;
        let mut hallada = None;
        for (i, l) in self.lineas.iter().enumerate() {
            let t = l.texto.trim();
            if let Some(nombre) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                en_seccion = nombre.trim().eq_ignore_ascii_case(seccion);
                continue;
            }
            if !en_seccion || t.starts_with(';') || t.starts_with('#') {
                continue;
            }
            if let Some(eq) = l.texto.find('=') {
                if l.texto[..eq].trim().eq_ignore_ascii_case(clave) {
                    if hallada.is_some() {
                        return None;
                    }
                    hallada = Some((i, eq));
                }
            }
        }
        hallada
    }

    pub fn leer(&self, seccion: &str, clave: &str) -> Option<&str> {
        self.buscar(seccion, clave)
            .map(|(i, eq)| self.lineas[i].texto[eq + 1..].trim())
    }

    /// Reemplaza solo el valor de una clave existente. `false` si la clave no existe.
    pub fn fijar(&mut self, seccion: &str, clave: &str, valor: &str) -> bool {
        let Some((i, eq)) = self.buscar(seccion, clave) else {
            return false;
        };
        let l = &mut self.lineas[i];
        l.texto.truncate(eq + 1);
        l.texto.push_str(valor);
        true
    }

    pub fn modo_rendimiento(&self) -> ModoRendimiento {
        match self.leer(SECCION_MODO, CLAVE_MODO) {
            Some(v) if v.eq_ignore_ascii_case(VALOR_RENDIMIENTO) => ModoRendimiento::Activo,
            Some(_) => ModoRendimiento::Inactivo,
            None => ModoRendimiento::Desconocido,
        }
    }
}

// ---------------------------------------------------------------- claves conocidas

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tipo {
    Bool,
    Entero(i64, i64),
    /// Decimal que Fortnite escribe con seis decimales (por ejemplo "120.000000").
    Decimal6(f64, f64),
}

impl Tipo {
    fn parsear(s: &str) -> Option<Tipo> {
        if s == "bool" {
            return Some(Tipo::Bool);
        }
        let (nombre, rango) = s.split_once(':')?;
        let (min, max) = rango.split_once("..")?;
        match nombre {
            "entero" => Some(Tipo::Entero(min.parse().ok()?, max.parse().ok()?)),
            "decimal6" => Some(Tipo::Decimal6(min.parse().ok()?, max.parse().ok()?)),
            _ => None,
        }
    }

    /// Valida un valor y lo devuelve como lo escribe el juego. `None` si el tipo no coincide.
    pub fn normalizar(&self, valor: &str) -> Option<String> {
        let v = valor.trim();
        match *self {
            Tipo::Bool if v.eq_ignore_ascii_case("true") => Some("True".into()),
            Tipo::Bool if v.eq_ignore_ascii_case("false") => Some("False".into()),
            Tipo::Bool => None,
            Tipo::Entero(min, max) => v
                .parse::<i64>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .map(|n| n.to_string()),
            Tipo::Decimal6(min, max) => v
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= min && *n <= max)
                .map(|n| format!("{n:.6}")),
        }
    }

    /// ¿El valor que hay hoy en el archivo tiene el tipo esperado? (sin exigir el rango)
    pub fn coincide(&self, valor: &str) -> bool {
        let v = valor.trim();
        match self {
            Tipo::Bool => v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false"),
            Tipo::Entero(..) => v.parse::<i64>().is_ok(),
            Tipo::Decimal6(..) => v.parse::<f64>().map(|n| n.is_finite()).unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClaveConocida {
    pub id: String,
    pub seccion: String,
    pub clave: String,
    pub tipo: Tipo,
    pub evidencia: Evidencia,
    pub descripcion: String,
}

pub fn parsear_tabla(texto: &str) -> Res<Vec<ClaveConocida>> {
    let mut v = Vec::new();
    for (n, linea) in texto.lines().enumerate() {
        let linea = linea.trim();
        if linea.is_empty() || linea.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = linea.split('|').collect();
        let malo = || AppError::Formato(format!("tabla de claves, línea {}", n + 1));
        if c.len() != 6 {
            return Err(malo());
        }
        v.push(ClaveConocida {
            id: c[0].to_string(),
            seccion: c[1].to_string(),
            clave: c[2].to_string(),
            tipo: Tipo::parsear(c[3]).ok_or_else(malo)?,
            evidencia: Evidencia::desde(c[4]).ok_or_else(malo)?,
            descripcion: c[5].to_string(),
        });
    }
    Ok(v)
}

pub fn claves_conocidas() -> Res<Vec<ClaveConocida>> {
    parsear_tabla(TABLA)
}

// ---------------------------------------------------------------- acceso al archivo

/// Ruta del .ini dentro de una carpeta LocalAppData.
pub fn ruta_ini(local_appdata: &Path) -> PathBuf {
    local_appdata.join(r"FortniteGame\Saved\Config\WindowsClient\GameUserSettings.ini")
}

pub fn cargar(ruta: &Path) -> Res<Ini> {
    verificar_archivo(ruta, Acceso::Leer)?;
    Ini::parsear(&std::fs::read(ruta).map_err(AppError::io("leer GameUserSettings.ini"))?)
}

pub fn leer_clave(ruta: &Path, seccion: &str, clave: &str) -> Res<Option<String>> {
    Ok(cargar(ruta)?.leer(seccion, clave).map(str::to_string))
}

pub fn solo_lectura(ruta: &Path) -> Res<bool> {
    verificar_archivo(ruta, Acceso::Leer)?;
    let m = std::fs::metadata(ruta).map_err(AppError::io("consultar el .ini"))?;
    Ok(m.permissions().readonly())
}

pub fn fijar_solo_lectura(ruta: &Path, activo: bool) -> Res<()> {
    verificar_archivo(ruta, Acceso::Escribir)?;
    let mut p = std::fs::metadata(ruta)
        .map_err(AppError::io("consultar el .ini"))?
        .permissions();
    p.set_readonly(activo);
    std::fs::set_permissions(ruta, p).map_err(AppError::io("cambiar el atributo de solo lectura"))
}

/// Cambia el valor de una clave existente, en el lugar (conserva atributos y permisos).
/// Quien llama debe haber comprobado que Fortnite y el launcher están cerrados.
pub fn escribir_clave(ruta: &Path, seccion: &str, clave: &str, valor: &str) -> Res<()> {
    let mut ini = cargar(ruta)?;
    if !ini.fijar(seccion, clave, valor) {
        return Err(AppError::Formato(format!(
            "la clave {clave} no existe en el .ini"
        )));
    }
    // Si el archivo ya era de solo lectura se levanta el atributo solo durante la escritura.
    let era_ro = solo_lectura(ruta)?;
    if era_ro {
        fijar_solo_lectura(ruta, false)?;
    }
    let escrito = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(ruta)?;
        f.write_all(&ini.serializar())?;
        f.sync_all()
    })()
    .map_err(AppError::io("escribir GameUserSettings.ini"));
    if era_ro {
        fijar_solo_lectura(ruta, true)?;
    }
    escrito
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "\
;METADATA=(Diff=true, UseCommands=true)\r\n\
[/Script/FortniteGame.FortGameUserSettings]\r\n\
bMotionBlur=True\r\n\
bUseVSync=True\r\n\
FrameRateLimit=60.000000\r\n\
ClaveQueNoConocemos=(A=1,B=\"x=y\")\r\n\
RecentSelections=\"uno\"\r\n\
RecentSelections=\"dos\"\r\n\
\r\n\
[ScalabilityGroups]\r\n\
; comentario del usuario\r\n\
sg.ShadowQuality=3\r\n\
sg.TextureQuality=alto\r\n\
\r\n\
[D3DRHIPreference]\r\n\
PreferredFeatureLevel=es31\r\n";

    const FGUS: &str = "/Script/FortniteGame.FortGameUserSettings";

    #[test]
    fn sin_cambios_es_identico_byte_a_byte() {
        for texto in [
            BASE.to_string(),
            BASE.replace("\r\n", "\n"),
            "a=1".into(),
            String::new(),
        ] {
            let ini = Ini::parsear(texto.as_bytes()).unwrap();
            assert_eq!(ini.serializar(), texto.as_bytes());
        }
    }

    #[test]
    fn clave_existente_cambia_solo_su_valor() {
        let mut ini = Ini::parsear(BASE.as_bytes()).unwrap();
        assert_eq!(ini.leer(FGUS, "bUseVSync"), Some("True"));
        assert!(ini.fijar(FGUS, "busevsync", "False"));
        let salida = String::from_utf8(ini.serializar()).unwrap();
        assert_eq!(salida, BASE.replace("bUseVSync=True", "bUseVSync=False"));
        assert!(
            salida.contains("; comentario del usuario\r\n"),
            "comentarios y CRLF preservados"
        );
        assert!(
            salida.contains("ClaveQueNoConocemos=(A=1,B=\"x=y\")"),
            "claves desconocidas intactas"
        );
    }

    #[test]
    fn clave_o_seccion_ausente_no_agrega_nada() {
        let mut ini = Ini::parsear(BASE.as_bytes()).unwrap();
        assert!(!ini.fijar(FGUS, "bNoExiste", "1"));
        assert!(!ini.fijar("SeccionAusente", "bUseVSync", "False"));
        // La clave existe, pero en otra sección.
        assert!(!ini.fijar("ScalabilityGroups", "bUseVSync", "False"));
        assert_eq!(ini.serializar(), BASE.as_bytes());
    }

    #[test]
    fn clave_repetida_es_ambigua_y_no_se_toca() {
        let mut ini = Ini::parsear(BASE.as_bytes()).unwrap();
        assert_eq!(ini.leer(FGUS, "RecentSelections"), None);
        assert!(!ini.fijar(FGUS, "RecentSelections", "x"));
    }

    #[test]
    fn bom_utf8_y_utf16_se_conservan() {
        let utf8 = [&[0xEF, 0xBB, 0xBF][..], BASE.as_bytes()].concat();
        let mut ini = Ini::parsear(&utf8).unwrap();
        assert!(ini.fijar(FGUS, "bMotionBlur", "False"));
        assert!(ini.serializar().starts_with(&[0xEF, 0xBB, 0xBF]));

        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(BASE.encode_utf16().flat_map(u16::to_le_bytes));
        let ini = Ini::parsear(&utf16).unwrap();
        assert_eq!(ini.leer("ScalabilityGroups", "sg.ShadowQuality"), Some("3"));
        assert_eq!(ini.serializar(), utf16);

        assert!(
            Ini::parsear(&[0x80, 0xFF, 0x41]).is_err(),
            "codificación desconocida: no se toca"
        );
    }

    #[test]
    fn ultima_linea_sin_salto() {
        let mut ini = Ini::parsear(b"[S]\nA=1").unwrap();
        assert!(ini.fijar("S", "A", "2"));
        assert_eq!(ini.serializar(), b"[S]\nA=2");
    }

    #[test]
    fn modo_rendimiento_activo_inactivo_y_desconocido() {
        let activo = Ini::parsear(BASE.as_bytes()).unwrap();
        assert_eq!(activo.modo_rendimiento(), ModoRendimiento::Activo);
        let inactivo = Ini::parsear(BASE.replace("es31", "sm6").as_bytes()).unwrap();
        assert_eq!(inactivo.modo_rendimiento(), ModoRendimiento::Inactivo);
        // Archivo de otra versión, sin la sección.
        let viejo = Ini::parsear(b"[ScalabilityGroups]\nsg.ShadowQuality=0\n").unwrap();
        assert_eq!(viejo.modo_rendimiento(), ModoRendimiento::Desconocido);
    }

    #[test]
    fn tipos_validan_y_normalizan() {
        assert_eq!(Tipo::Bool.normalizar("false").as_deref(), Some("False"));
        assert_eq!(Tipo::Bool.normalizar("0"), None);
        assert_eq!(Tipo::Entero(0, 3).normalizar("2").as_deref(), Some("2"));
        assert_eq!(Tipo::Entero(0, 3).normalizar("7"), None);
        assert_eq!(
            Tipo::Decimal6(30.0, 500.0).normalizar("120").as_deref(),
            Some("120.000000")
        );
        assert_eq!(Tipo::Decimal6(30.0, 500.0).normalizar("NaN"), None);
        // Valor inesperado en el archivo del usuario ("alto" donde va un entero).
        assert!(!Tipo::Entero(0, 3).coincide("alto"));
        assert!(Tipo::Decimal6(30.0, 500.0).coincide("60.000000"));
    }

    #[test]
    fn tabla_embebida_es_valida_y_sin_ids_repetidos() {
        let t = claves_conocidas().unwrap();
        assert!(!t.is_empty());
        for (i, c) in t.iter().enumerate() {
            assert!(t[..i].iter().all(|o| o.id != c.id), "id repetido: {}", c.id);
        }
        assert!(parsear_tabla("a|b|c|entero:x..3|solida|d").is_err());
        assert!(parsear_tabla("a|b|c").is_err());
    }

    #[test]
    fn escribir_en_disco_respeta_solo_lectura() {
        let dir = std::env::temp_dir()
            .join(format!("broukenfps-test-{}", std::process::id()))
            .join(r"FortniteGame\Saved\Config\WindowsClient");
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join("GameUserSettings.ini");
        let _ = fijar_solo_lectura(&ruta, false);
        std::fs::write(&ruta, BASE).unwrap();
        fijar_solo_lectura(&ruta, true).unwrap();

        escribir_clave(&ruta, FGUS, "bUseVSync", "False").unwrap();
        assert_eq!(
            leer_clave(&ruta, FGUS, "bUseVSync").unwrap().as_deref(),
            Some("False")
        );
        assert!(
            solo_lectura(&ruta).unwrap(),
            "el atributo original se conserva"
        );
        assert!(escribir_clave(&ruta, FGUS, "bNoExiste", "1").is_err());

        fijar_solo_lectura(&ruta, false).unwrap();
        // Un archivo con otro nombre queda fuera de la lista blanca.
        let ajeno = dir.join("Otro.ini");
        std::fs::write(&ajeno, BASE).unwrap();
        assert!(matches!(
            escribir_clave(&ajeno, FGUS, "bUseVSync", "False"),
            Err(AppError::NoPermitido(_))
        ));
    }
}
