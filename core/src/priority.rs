//! Prioridad de CPU del juego mediante IFEO PerfOptions: Windows la aplica al CREAR el
//! proceso, así que no se abre ni se modifica el proceso del juego (no se usa
//! SetPriorityClass sobre Fortnite). Epic no tiene postura oficial sobre esta clave.
use crate::error::{AppError, Res};
use crate::lista_blanca::{
    reg_borrar_clave_si_vacia, reg_borrar_valor, reg_escribir_dword, reg_leer_dword, IFEO_FORTNITE,
    IFEO_PERF,
};

const VALOR: &str = "CpuPriorityClass";
/// Valores de CpuPriorityClass según la documentación de la comunidad (NO VERIFICADO
/// contra documentación oficial de Microsoft): 1 Idle, 2 Normal, 3 High, 5 Below Normal,
/// 6 Above Normal. El 4 (Realtime) no se escribe nunca.
pub const ALTA: u32 = 3;
pub const SOBRE_NORMAL: u32 = 6;
const PERMITIDOS: [u32; 5] = [1, 2, 3, 5, 6];

pub fn texto(v: u32) -> &'static str {
    match v {
        1 => "Inactiva",
        2 => "Normal",
        3 => "Alta",
        5 => "Bajo lo normal",
        6 => "Sobre lo normal",
        _ => "Desconocida",
    }
}

/// Valor actual de la clave. `None` si no existe.
pub fn leer() -> Res<Option<u32>> {
    reg_leer_dword(IFEO_PERF, VALOR)
}

/// Escribe el valor, o con `None` lo borra junto con las claves que hayan quedado vacías.
pub fn escribir(v: Option<u32>) -> Res<()> {
    match v {
        Some(n) if PERMITIDOS.contains(&n) => reg_escribir_dword(IFEO_PERF, VALOR, n),
        Some(n) => Err(AppError::NoPermitido(format!("CpuPriorityClass={n}"))),
        None => {
            reg_borrar_valor(IFEO_PERF, VALOR)?;
            reg_borrar_clave_si_vacia(IFEO_PERF)?;
            reg_borrar_clave_si_vacia(IFEO_FORTNITE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nunca_tiempo_real() {
        assert!(matches!(escribir(Some(4)), Err(AppError::NoPermitido(_))));
        assert!(matches!(escribir(Some(0)), Err(AppError::NoPermitido(_))));
    }
}
