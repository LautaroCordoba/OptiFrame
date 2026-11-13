//! Funciones por plan. Es una capa separada: NO afecta al backup, al journal ni a la
//! restauración, que están siempre disponibles (también sin licencia).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Gratis,
    Pago,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Funcion {
    Diagnostico,
    Restauracion,
    IniBasico,
    ComparacionBasica,
    Energia,
    PrioridadCpu,
    Limpieza,
    // De pago (a futuro):
    Procesos,
    Nvidia,
    PerfilesActualizados,
    MasJuegos,
}

pub fn habilitada(plan: Plan, f: Funcion) -> bool {
    use Funcion::*;
    match f {
        Procesos | Nvidia | PerfilesActualizados | MasJuegos => plan == Plan::Pago,
        Diagnostico | Restauracion | IniBasico | ComparacionBasica | Energia | PrioridadCpu
        | Limpieza => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restaurar_y_diagnosticar_siempre_disponibles() {
        for plan in [Plan::Gratis, Plan::Pago] {
            assert!(habilitada(plan, Funcion::Restauracion));
            assert!(habilitada(plan, Funcion::Diagnostico));
        }
        assert!(!habilitada(Plan::Gratis, Funcion::Nvidia));
        assert!(habilitada(Plan::Pago, Funcion::Procesos));
    }
}
