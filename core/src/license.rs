//! Licencias: stub aislado. La validación contra servidor con tolerancia offline es de la
//! Fase 4. Nada del resto del programa depende de este módulo salvo para saber el plan.
use crate::features::Plan;

/// Plan vigente.
// shortcut: hasta la Fase 4 no hay licencias y todas las funciones están habilitadas para
// poder probarlas; cuando exista la validación real, sin licencia válida devuelve Gratis.
pub fn plan_actual() -> Plan {
    Plan::Pago
}
