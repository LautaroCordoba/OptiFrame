//! Plan de energía: leer el GUID activo y activar otro por GUID (nunca por nombre).
//! No se toca hibernación, VBS/Memory Integrity, Game Mode ni Game Bar.
use crate::error::{AppError, Res};
use std::ptr::null_mut;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
};

/// GUID del plan "Alto rendimiento" que trae Windows.
pub const ALTO_RENDIMIENTO: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
/// GUID del plan "Máximo rendimiento" (Ultimate Performance) de Windows.
pub const MAXIMO_RENDIMIENTO: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

/// Nombre que el usuario le puso a un plan (los de fábrica traen un recurso, no un texto).
pub fn nombre_real(guid: &str) -> Option<String> {
    let g = desde_texto(guid)?;
    let mut tam = 0u32;
    // SAFETY: primera llamada pide el tamaño; la segunda llena un búfer de ese tamaño.
    let bytes = unsafe {
        PowerReadFriendlyName(
            null_mut(),
            &g,
            std::ptr::null(),
            std::ptr::null(),
            null_mut(),
            &mut tam,
        );
        if tam < 2 {
            return None;
        }
        let mut buf = vec![0u8; tam as usize];
        if PowerReadFriendlyName(
            null_mut(),
            &g,
            std::ptr::null(),
            std::ptr::null(),
            buf.as_mut_ptr(),
            &mut tam,
        ) != 0
        {
            return None;
        }
        buf
    };
    let u: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let t = crate::lista_blanca::de_ancho(&u);
    // "@%SystemRoot%\system32\powrprof.dll,-N" es un recurso de Windows, no un nombre.
    (!t.is_empty() && !t.starts_with('@')).then_some(t)
}

/// Nombre para mostrar: el de fábrica, el que le puso el usuario o "Personalizado".
pub fn nombre_largo(guid: &str) -> String {
    match nombre(guid) {
        "Personalizado" => nombre_real(guid).unwrap_or_else(|| "Personalizado".into()),
        n => n.to_string(),
    }
}

/// ¿Es uno de los planes que trae Windows? Un plan personalizado (el que armó el usuario o
/// una herramienta de ajuste) nunca se toca.
pub fn es_de_fabrica(guid: &str) -> bool {
    nombre(guid) != "Personalizado"
}

/// ¿El plan ya es de alto o máximo rendimiento? Entonces cambiarlo no mejora nada y
/// podría ser un paso atrás (por ejemplo, de "Máximo rendimiento" a "Alto rendimiento").
pub fn es_maximo(guid: &str) -> bool {
    if guid == ALTO_RENDIMIENTO || guid == MAXIMO_RENDIMIENTO {
        return true;
    }
    let n = nombre_real(guid).unwrap_or_default().to_lowercase();
    [
        "máximo rendimiento",
        "maximo rendimiento",
        "rendimiento máximo",
        "ultimate performance",
        "alto rendimiento",
        "high performance",
    ]
    .iter()
    .any(|p| n.contains(p))
}

/// Nombre legible de los planes de fábrica; cualquier otro es "personalizado".
pub fn nombre(guid: &str) -> &'static str {
    match guid {
        "381b4222-f694-41f0-9685-ff5bb260df2e" => "Equilibrado",
        ALTO_RENDIMIENTO => "Alto rendimiento",
        "a1841308-3541-4fab-bc81-f71556f20b4a" => "Economizador",
        MAXIMO_RENDIMIENTO => "Máximo rendimiento",
        _ => "Personalizado",
    }
}

fn a_texto(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

fn desde_texto(s: &str) -> Option<GUID> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || s.len() != 36 {
        return None;
    }
    let n = u128::from_str_radix(&hex, 16).ok()?;
    Some(GUID::from_u128(n))
}

/// GUID del plan de energía activo, en minúsculas.
pub fn plan_activo() -> Res<String> {
    let mut p: *mut GUID = null_mut();
    // SAFETY: la API reserva el GUID; lo copiamos y lo liberamos con LocalFree.
    unsafe {
        let r = PowerGetActiveScheme(null_mut(), &mut p);
        if r != 0 || p.is_null() {
            return Err(AppError::Win32 {
                api: "PowerGetActiveScheme",
                codigo: r,
            });
        }
        let texto = a_texto(&*p);
        LocalFree(p as _);
        Ok(texto)
    }
}

/// Activa un plan por GUID. Es la misma operación que `powercfg /setactive <guid>`,
/// hecha con la API para que la restauración sea inmediata y no dependa de otro proceso.
pub fn activar(guid: &str) -> Res<()> {
    let g = desde_texto(guid)
        .ok_or_else(|| AppError::Formato(format!("GUID de plan inválido: {guid}")))?;
    // SAFETY: `g` vive durante la llamada.
    let r = unsafe { PowerSetActiveScheme(null_mut(), &g) };
    if r != 0 {
        return Err(AppError::Win32 {
            api: "PowerSetActiveScheme",
            codigo: r,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_ida_y_vuelta() {
        let g = desde_texto(ALTO_RENDIMIENTO).unwrap();
        assert_eq!(a_texto(&g), ALTO_RENDIMIENTO);
        assert!(desde_texto("no-es-un-guid").is_none());
        assert!(desde_texto("").is_none());
    }

    #[test]
    fn un_plan_personalizado_nunca_es_de_fabrica() {
        // El GUID de un plan armado por el usuario (como el de esta PC de desarrollo).
        assert!(!es_de_fabrica("01001011-0100-1111-0101-001188888884"));
        assert!(!es_de_fabrica(""));
        for g in [
            "381b4222-f694-41f0-9685-ff5bb260df2e",
            "a1841308-3541-4fab-bc81-f71556f20b4a",
            ALTO_RENDIMIENTO,
            MAXIMO_RENDIMIENTO,
        ] {
            assert!(es_de_fabrica(g), "{g}");
        }
    }

    #[test]
    fn planes_de_fabrica_de_rendimiento_no_se_tocan() {
        assert!(es_maximo(ALTO_RENDIMIENTO) && es_maximo(MAXIMO_RENDIMIENTO));
        // Equilibrado y Economizador sí se pueden mejorar.
        assert!(!es_maximo("381b4222-f694-41f0-9685-ff5bb260df2e"));
        assert!(!es_maximo("a1841308-3541-4fab-bc81-f71556f20b4a"));
        assert!(!es_maximo("no-es-un-guid"));
    }

    #[test]
    fn el_nombre_largo_del_plan_activo_no_esta_vacio() {
        assert!(!nombre_largo(&plan_activo().unwrap()).is_empty());
    }

    #[test]
    fn lee_el_plan_activo() {
        let p = plan_activo().unwrap();
        assert_eq!(p.len(), 36);
        assert!(desde_texto(&p).is_some());
    }
}
