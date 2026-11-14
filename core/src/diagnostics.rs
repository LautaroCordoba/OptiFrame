//! Diagnóstico: avisos a partir de la ficha y del estado actual, y los pasos manuales
//! que el programa solo muestra (nunca automatiza).
use crate::fortnite_ini::ModoRendimiento;
use crate::hardware::{Disco, Fabricante, Ficha};
use crate::power;
use crate::processes::Pesado;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nivel {
    Info,
    Advertencia,
}

#[derive(Clone, Debug)]
pub struct Aviso {
    pub nivel: Nivel,
    pub texto: String,
}

/// Estado observado al diagnosticar, además de la ficha.
pub struct Estado<'a> {
    pub modo_rendimiento: Option<ModoRendimiento>,
    pub juego_abierto: bool,
    pub usuario_elevado_distinto: bool,
    pub pesados: &'a [Pesado],
    pub ram_libre_mb: u64,
    /// Planificación de GPU acelerada por hardware: `Some(true)` activada, `Some(false)`
    /// apagada, `None` si no se puede saber (Windows viejo o sin la clave).
    pub hags: Option<bool>,
}

/// Estado de la planificación de GPU acelerada por hardware (solo lectura de `HwSchMode`).
pub fn hags_activo() -> Option<bool> {
    crate::lista_blanca::reg_leer_dword(crate::lista_blanca::REG_GRAFICOS, "HwSchMode")
        .ok()
        .flatten()
        .map(|m| m == 2)
}

pub fn analizar(f: &Ficha, e: &Estado) -> Vec<Aviso> {
    let mut v = Vec::new();
    let mut aviso = |nivel, texto: String| v.push(Aviso { nivel, texto });
    use Nivel::*;

    match e.modo_rendimiento {
        Some(ModoRendimiento::Activo) => aviso(Info, "Fortnite está en Modo Rendimiento.".into()),
        Some(ModoRendimiento::Inactivo) => aviso(
            Advertencia,
            "Fortnite no está en Modo Rendimiento. Activalo en Configuración > Video > Modo de \
             renderizado > Rendimiento y reiniciá el juego (el primer arranque puede descargar \
             contenido adicional)."
                .into(),
        ),
        Some(ModoRendimiento::Desconocido) => aviso(
            Advertencia,
            "No se pudo determinar el modo de renderizado: la clave no está en tu archivo.".into(),
        ),
        None => aviso(
            Advertencia,
            "No se encontró GameUserSettings.ini. Abrí Fortnite una vez para que lo cree.".into(),
        ),
    }
    if e.juego_abierto {
        aviso(
            Advertencia,
            "Fortnite está abierto: los cambios del .ini y de la prioridad de CPU no tienen efecto hasta reiniciarlo."
                .into(),
        );
    }
    if e.usuario_elevado_distinto {
        aviso(
            Advertencia,
            "El programa se elevó con una cuenta distinta a la de tu sesión: vas a tener que elegir de qué usuario es la configuración de Fortnite."
                .into(),
        );
    }
    if f.ram_modulos == Some(1) {
        aviso(
            Advertencia,
            "Memoria en un solo módulo: funciona en un solo canal y eso limita los FPS mínimos."
                .into(),
        );
    }
    if f.ram_mb > 0 && f.ram_mb < 7500 {
        aviso(
            Advertencia,
            format!(
                "Poca memoria ({} MB): cerrá programas antes de jugar.",
                f.ram_mb
            ),
        );
    }
    if e.hags == Some(false) {
        aviso(
            Info,
            "La planificación de GPU acelerada por hardware está apagada. Si tu tarjeta la \
             admite, activala en Configuración de Windows > Sistema > Pantalla > Gráficos y \
             reiniciá la PC: puede mejorar la fluidez. Hay que medirlo, y el programa no la \
             cambia porque exige reiniciar."
                .into(),
        );
    }
    if e.ram_libre_mb > 0 && e.ram_libre_mb < 2000 {
        aviso(
            Advertencia,
            format!(
                "Solo hay {} MB de memoria libre en este momento.",
                e.ram_libre_mb
            ),
        );
    }
    if f.disco_juego == Disco::Hdd {
        aviso(
            Advertencia,
            "El juego está en un disco mecánico: la carga de texturas puede causar tirones.".into(),
        );
    }
    if f.gpu_generacion.is_none() {
        aviso(
            Advertencia,
            "Tarjeta de video fuera de la tabla conocida: hardware NO VALIDADO.".into(),
        );
    }
    if f.gpu_generacion.as_deref() == Some("pascal") {
        aviso(
            Info,
            "Las GeForce GTX 10 ya solo reciben actualizaciones de seguridad del driver: mantenelo al día, sin esperar mejoras de FPS."
                .into(),
        );
    }
    if f.gpu_fabricante != Fabricante::Nvidia {
        aviso(Info, "El módulo de NVIDIA no aplica a esta tarjeta; siguen activos el .ini, el sistema y el diagnóstico.".into());
    }
    if !f.plan_energia.is_empty() && !power::es_maximo(&f.plan_energia) {
        aviso(
            Info,
            format!(
                "Plan de energía actual: {}.",
                power::nombre_largo(&f.plan_energia)
            ),
        );
    }
    let activos = e.pesados.iter().filter(|p| p.cpu_pct >= 1.0).count();
    if activos > 0 {
        aviso(
            Advertencia,
            format!("{activos} programa(s) de terceros están usando CPU. Podés bajarles la prioridad desde Configuración."),
        );
    }
    v
}

/// Pasos que el programa solo muestra: los hace el usuario.
pub const PASOS_MANUALES: [&str; 5] = [
    "En el launcher de Epic: quitá las texturas de alta resolución (ahorra más de 14 GB y es compatible con el modo rendimiento). No uses parámetros de lanzamiento; como mucho -NOSPLASH, que es solo cosmético.",
    "Limitá los FPS a un valor que tu PC sostenga siempre: estabiliza el tiempo entre frames.",
    "Si los tirones persisten: verificá los archivos del juego desde el launcher.",
    "Mantené el driver de video al día con la rama de seguridad (sin esperar mejoras de FPS).",
    "En el juego, con tarjeta NVIDIA: NVIDIA Reflex Low Latency en On + Boost (si no aparece en el menú con tu tarjeta, no está disponible).",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::tests::{ficha_desconocida, ficha_i3_1050};

    fn estado(modo: Option<ModoRendimiento>) -> Estado<'static> {
        Estado {
            modo_rendimiento: modo,
            juego_abierto: false,
            usuario_elevado_distinto: false,
            pesados: &[],
            ram_libre_mb: 4000,
            hags: None,
        }
    }

    #[test]
    fn avisos_de_hardware_conocido() {
        let a = analizar(&ficha_i3_1050(), &estado(Some(ModoRendimiento::Inactivo)));
        let hay = |parte: &str| a.iter().any(|x| x.texto.contains(parte));
        assert!(
            hay("no está en Modo Rendimiento") && hay("un solo canal") && hay("disco mecánico")
        );
        assert!(!hay("NO VALIDADO"));
    }

    #[test]
    fn avisos_de_hardware_desconocido_y_usuario_distinto() {
        let mut e = estado(None);
        e.usuario_elevado_distinto = true;
        let a = analizar(&ficha_desconocida(), &e);
        let hay = |parte: &str| a.iter().any(|x| x.texto.contains(parte));
        assert!(
            hay("NO VALIDADO")
                && hay("cuenta distinta")
                && hay("No se encontró GameUserSettings.ini")
        );
    }
}
