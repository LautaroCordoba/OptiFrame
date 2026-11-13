//! Telemetría: la versión base NO hace conexiones de red. Solo existe el trait y una
//! implementación nula. A futuro: opt-in explícito, contenido visible antes de enviar,
//! borrado a pedido y política de privacidad.

pub trait Telemetry {
    /// Recibe una línea del registro de sesiones (ya sin datos personales).
    fn enviar(&self, registro: &str);
}

/// Implementación nula: descarta todo.
pub struct Nula;

impl Telemetry for Nula {
    fn enviar(&self, _registro: &str) {}
}
