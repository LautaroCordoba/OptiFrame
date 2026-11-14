//! Comparación A/B (base vs optimizada) y prueba a ciegas.
//!
//! Reglas (públicas y reproducibles):
//! - Mínimo 3 corridas por condición. La primera corrida después de cada cambio de
//!   condición se descarta como calentamiento (compilación de shaders).
//! - La métrica principal es el 1 % low. Hay diferencia significativa solo si la
//!   diferencia entre las medias supera 2 veces el mayor desvío entre corridas Y supera
//!   el 3 % de la base. Si no, el veredicto es "sin diferencia significativa".
//! - Nunca se informa un porcentaje sin la cantidad de corridas y su variación.
use crate::metrics::Stats;
use std::hash::{BuildHasher, Hasher};

pub const CORRIDAS_MIN: usize = 3;
/// Diferencia de uso de CPU (en puntos) a partir de la cual se avisa que la carga en
/// segundo plano no fue comparable.
const CARGA_DISTINTA: f64 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condicion {
    Base,
    Optimizada,
}

impl Condicion {
    pub fn texto(self) -> &'static str {
        match self {
            Condicion::Base => "base",
            Condicion::Optimizada => "optimizada",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Corrida {
    pub condicion: Condicion,
    /// `None` si no hubo captura de frames (el medidor no pudo capturar).
    pub stats: Option<Stats>,
    pub frametimes: Vec<f64>,
    pub cpu_pct: f64,
    pub ram_libre_mb: u64,
    /// Prueba a ciegas: (fluidez, respuesta), de 1 a 5.
    pub puntaje: Option<(u8, u8)>,
}

#[derive(Clone, Debug, Default)]
pub struct Comparacion {
    pub corridas: Vec<Corrida>,
    pub ciega: bool,
}

/// Media y desvío estándar muestral.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medida {
    pub media: f64,
    pub desvio: f64,
}

fn medida(valores: &[f64]) -> Medida {
    let n = valores.len() as f64;
    let media = valores.iter().sum::<f64>() / n;
    let desvio = if valores.len() > 1 {
        (valores.iter().map(|v| (v - media).powi(2)).sum::<f64>() / (n - 1.0)).sqrt()
    } else {
        0.0
    };
    Medida { media, desvio }
}

#[derive(Clone, Debug)]
pub struct Resumen {
    /// Corridas válidas con captura de frames.
    pub n: usize,
    pub fps: Medida,
    pub low1: Medida,
    pub low01: Medida,
    pub picos: Medida,
    pub cpu: Medida,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Veredicto {
    SinDatos(String),
    SinDiferencia,
    Mejora,
    Empeora,
}

impl Comparacion {
    /// Corridas de una condición, sin las de calentamiento.
    pub fn validas(&self, c: Condicion) -> Vec<&Corrida> {
        let mut previa = None;
        self.corridas
            .iter()
            .filter(|r| {
                let calentamiento = previa != Some(r.condicion);
                previa = Some(r.condicion);
                !calentamiento && r.condicion == c
            })
            .collect()
    }

    pub fn resumen(&self, c: Condicion) -> Option<Resumen> {
        let validas = self.validas(c);
        let stats: Vec<&Stats> = validas.iter().filter_map(|r| r.stats.as_ref()).collect();
        if stats.is_empty() {
            return None;
        }
        let de = |f: fn(&Stats) -> f64| medida(&stats.iter().map(|s| f(s)).collect::<Vec<_>>());
        Some(Resumen {
            n: stats.len(),
            fps: de(|s| s.fps_prom),
            low1: de(|s| s.low1),
            low01: de(|s| s.low01),
            picos: de(|s| s.picos as f64),
            cpu: medida(&validas.iter().map(|r| r.cpu_pct).collect::<Vec<_>>()),
        })
    }

    pub fn veredicto(&self) -> Veredicto {
        let cuenta = |c| self.corridas.iter().filter(|r| r.condicion == c).count();
        if cuenta(Condicion::Base) == 0 {
            return Veredicto::SinDatos("falta la sesión base".into());
        }
        if cuenta(Condicion::Base) < CORRIDAS_MIN || cuenta(Condicion::Optimizada) < CORRIDAS_MIN {
            return Veredicto::SinDatos(format!(
                "hacen falta al menos {CORRIDAS_MIN} corridas por condición"
            ));
        }
        let (Some(base), Some(opt)) = (
            self.resumen(Condicion::Base),
            self.resumen(Condicion::Optimizada),
        ) else {
            return Veredicto::SinDatos(
                "no hubo captura de frames (el medidor no pudo capturar)".into(),
            );
        };
        if base.n < 2 || opt.n < 2 {
            return Veredicto::SinDatos(
                "no hay suficientes corridas válidas con captura de frames".into(),
            );
        }
        let delta = opt.low1.media - base.low1.media;
        let ruido = base.low1.desvio.max(opt.low1.desvio);
        if delta.abs() <= 2.0 * ruido || delta.abs() <= 0.03 * base.low1.media {
            Veredicto::SinDiferencia
        } else if delta > 0.0 {
            Veredicto::Mejora
        } else {
            Veredicto::Empeora
        }
    }

    /// La carga en segundo plano difirió de forma notable entre condiciones.
    pub fn carga_distinta(&self) -> bool {
        let cpu = |c| {
            let v: Vec<f64> = self.validas(c).iter().map(|r| r.cpu_pct).collect();
            (!v.is_empty()).then(|| medida(&v).media)
        };
        match (cpu(Condicion::Base), cpu(Condicion::Optimizada)) {
            (Some(a), Some(b)) => (a - b).abs() > CARGA_DISTINTA,
            _ => false,
        }
    }

    /// Veredicto en texto, siempre con la cantidad de corridas y la variación.
    pub fn veredicto_texto(&self) -> String {
        let v = self.veredicto();
        let (Some(b), Some(o)) = (
            self.resumen(Condicion::Base),
            self.resumen(Condicion::Optimizada),
        ) else {
            return match v {
                Veredicto::SinDatos(m) => format!("Sin datos suficientes: {m}."),
                _ => "Sin datos suficientes.".into(),
            };
        };
        let detalle = format!(
            "1 % low: base {:.1} ± {:.1} FPS ({} corridas válidas), optimizada {:.1} ± {:.1} FPS ({} corridas válidas)",
            b.low1.media, b.low1.desvio, b.n, o.low1.media, o.low1.desvio, o.n
        );
        let pct = (o.low1.media - b.low1.media) / b.low1.media * 100.0;
        let mut texto = match v {
            Veredicto::SinDatos(m) => format!("Sin datos suficientes: {m}."),
            Veredicto::SinDiferencia => format!(
                "Sin diferencia significativa: la diferencia está dentro de la variación entre corridas. {detalle}."
            ),
            Veredicto::Mejora => format!("Mejora medida de {pct:.1} % en el 1 % low. {detalle}."),
            Veredicto::Empeora => format!("Empeoró {:.1} % en el 1 % low. {detalle}.", pct.abs()),
        };
        if self.carga_distinta() {
            texto.push_str(" Atención: la carga en segundo plano fue distinta entre las dos sesiones, así que la comparación es menos confiable.");
        }
        texto
    }
}

/// Comparación automática entre sesiones guardadas del historial: el 1 % low de las sesiones
/// sin optimizar contra las optimizadas. Con al menos `CORRIDAS_MIN` sesiones de cada tipo se
/// aplican las reglas de `Comparacion::veredicto` (diferencia mayor que 2 desvíos y que el
/// 3 % de la base). Con menos, la comparación es orientativa y lo dice: con una sola sesión no
/// se puede medir la variación. Siempre informa cuántas sesiones hay de cada una.
pub fn comparar_sesiones(base: &[&Stats], opt: &[&Stats]) -> String {
    if base.is_empty() || opt.is_empty() {
        return format!(
            "Hay {} sesiones con optimización y {} sin optimizar. Jugá al menos una de cada una para comparar.",
            opt.len(),
            base.len()
        );
    }
    let low1 = |v: &[&Stats]| medida(&v.iter().map(|s| s.low1).collect::<Vec<_>>());
    let (b, o) = (low1(base), low1(opt));
    let delta = o.media - b.media;
    let pct = delta / b.media * 100.0;
    if base.len() < CORRIDAS_MIN || opt.len() < CORRIDAS_MIN {
        let sentido = if delta >= 0.0 { "más" } else { "menos" };
        return format!(
            "Comparación orientativa ({} con optimización, {} sin): 1 % low de {:.0} FPS con optimización contra {:.0} FPS sin optimizar, {:.1} % {sentido}. Con menos de {CORRIDAS_MIN} sesiones de cada tipo no se puede medir la variación, así que todavía no es concluyente.",
            opt.len(),
            base.len(),
            o.media,
            b.media,
            pct.abs()
        );
    }
    let detalle = format!(
        "1 % low: {:.0} ± {:.0} FPS con optimización ({} sesiones) y {:.0} ± {:.0} FPS sin optimizar ({} sesiones)",
        o.media,
        o.desvio,
        opt.len(),
        b.media,
        b.desvio,
        base.len()
    );
    if delta.abs() <= 2.0 * b.desvio.max(o.desvio) || delta.abs() <= 0.03 * b.media {
        format!("Sin diferencia significativa: la diferencia está dentro de la variación entre sesiones. {detalle}.")
    } else if delta > 0.0 {
        format!("Mejora medida de {pct:.1} % en el 1 % low. {detalle}.")
    } else {
        format!("Empeoró {:.1} % en el 1 % low. {detalle}.", pct.abs())
    }
}

/// Orden aleatorio de las dos condiciones para la prueba a ciegas. Se mantienen en
/// bloques porque cambiar de condición exige reiniciar el juego.
pub fn orden_ciego() -> [Condicion; 2] {
    // RandomState se siembra con aleatoriedad del sistema: alcanza para sortear un orden.
    let azar = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    if azar & 1 == 0 {
        [Condicion::Base, Condicion::Optimizada]
    } else {
        [Condicion::Optimizada, Condicion::Base]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    fn sesion(low1: f64) -> Stats {
        Stats {
            frames: 1000,
            fps_prom: low1 + 20.0,
            low1,
            low01: low1 - 5.0,
            p99_ms: 20.0,
            mediana_ms: 10.0,
            picos: 0,
        }
    }

    #[test]
    fn sin_una_de_las_dos_condiciones_dice_cuantas_hay() {
        let a = sesion(60.0);
        let t = comparar_sesiones(&[], &[&a, &a, &a]);
        assert!(
            t.contains("3 sesiones con optimización y 0 sin optimizar"),
            "{t}"
        );
    }

    #[test]
    fn con_una_sesion_de_cada_tipo_es_orientativa() {
        let (con, sin) = (sesion(66.0), sesion(60.0));
        let t = comparar_sesiones(&[&sin], &[&con]);
        assert!(
            t.starts_with("Comparación orientativa (1 con optimización, 1 sin)"),
            "{t}"
        );
        assert!(
            t.contains("10.0 % más") && t.contains("no es concluyente"),
            "{t}"
        );
        let t = comparar_sesiones(&[&con], &[&sin]);
        assert!(t.contains("9.1 % menos"), "{t}");
    }

    #[test]
    fn sesiones_mejora_y_sin_diferencia() {
        let con = [sesion(70.0), sesion(72.0), sesion(71.0)];
        let sin = [sesion(50.0), sesion(52.0), sesion(51.0)];
        let t = comparar_sesiones(
            &sin.iter().collect::<Vec<_>>(),
            &con.iter().collect::<Vec<_>>(),
        );
        assert!(t.starts_with("Mejora medida de"), "{t}");
        let t = comparar_sesiones(
            &con.iter().collect::<Vec<_>>(),
            &sin.iter().collect::<Vec<_>>(),
        );
        assert!(t.starts_with("Empeoró"), "{t}");
        let ruidoso = [sesion(40.0), sesion(80.0), sesion(60.0)];
        let t = comparar_sesiones(
            &ruidoso.iter().collect::<Vec<_>>(),
            &con.iter().collect::<Vec<_>>(),
        );
        assert!(t.starts_with("Sin diferencia significativa"), "{t}");
    }

    use super::*;
    use crate::metrics::estadisticas;

    /// Corrida sintética con `fps` constantes y un tirón de `tiron_ms`.
    pub fn corrida(condicion: Condicion, fps: f64, tiron_ms: f64) -> Corrida {
        let mut frametimes = vec![1000.0 / fps; 500];
        frametimes.push(tiron_ms);
        Corrida {
            condicion,
            stats: estadisticas(&frametimes, 2.5),
            frametimes,
            cpu_pct: 50.0,
            ram_libre_mb: 3000,
            puntaje: None,
        }
    }

    pub fn comparacion(base: &[(f64, f64)], opt: &[(f64, f64)]) -> Comparacion {
        let mut c = Comparacion::default();
        c.corridas
            .extend(base.iter().map(|(f, t)| corrida(Condicion::Base, *f, *t)));
        c.corridas.extend(
            opt.iter()
                .map(|(f, t)| corrida(Condicion::Optimizada, *f, *t)),
        );
        c
    }

    #[test]
    fn descarta_el_calentamiento_tras_cada_cambio() {
        let c = comparacion(
            &[(10.0, 500.0), (60.0, 30.0), (60.0, 30.0)],
            &[(10.0, 500.0), (90.0, 20.0), (90.0, 20.0)],
        );
        assert_eq!(c.validas(Condicion::Base).len(), 2);
        assert_eq!(c.validas(Condicion::Optimizada).len(), 2);
        // La corrida de calentamiento (10 FPS) no contamina la media.
        assert!((c.resumen(Condicion::Base).unwrap().fps.media - 60.0).abs() < 1.0);
    }

    #[test]
    fn mejora_clara_y_empeoramiento() {
        let c = comparacion(&[(60.0, 40.0); 3], &[(60.0, 20.0); 3]);
        assert_eq!(c.veredicto(), Veredicto::Mejora);
        let texto = c.veredicto_texto();
        assert!(
            texto.contains("corridas válidas") && texto.contains('±'),
            "{texto}"
        );
        let c = comparacion(&[(60.0, 20.0); 3], &[(60.0, 40.0); 3]);
        assert_eq!(c.veredicto(), Veredicto::Empeora);
    }

    #[test]
    fn datos_ruidosos_dan_sin_diferencia_significativa() {
        // La base varía entre corridas más que la diferencia entre condiciones.
        let c = comparacion(
            &[(60.0, 40.0), (60.0, 25.0), (60.0, 50.0)],
            &[(60.0, 30.0), (60.0, 33.0), (60.0, 31.0)],
        );
        assert_eq!(c.veredicto(), Veredicto::SinDiferencia);
        assert!(c
            .veredicto_texto()
            .starts_with("Sin diferencia significativa"));
        assert!(!c.veredicto_texto().contains('%') || c.veredicto_texto().contains("1 % low"));
    }

    #[test]
    fn base_ausente_pocas_corridas_o_sin_captura() {
        let c = comparacion(&[], &[(60.0, 20.0); 3]);
        assert_eq!(
            c.veredicto(),
            Veredicto::SinDatos("falta la sesión base".into())
        );
        let c = comparacion(&[(60.0, 20.0); 2], &[(60.0, 20.0); 3]);
        assert!(matches!(c.veredicto(), Veredicto::SinDatos(_)));
        let mut c = comparacion(&[(60.0, 40.0); 3], &[(60.0, 20.0); 3]);
        c.corridas.iter_mut().for_each(|r| r.stats = None);
        assert!(matches!(c.veredicto(), Veredicto::SinDatos(m) if m.contains("medidor")));
        assert!(c.veredicto_texto().starts_with("Sin datos suficientes"));
    }

    #[test]
    fn avisa_si_la_carga_de_fondo_fue_distinta() {
        let mut c = comparacion(&[(60.0, 40.0); 3], &[(60.0, 20.0); 3]);
        assert!(!c.carga_distinta());
        c.corridas
            .iter_mut()
            .filter(|r| r.condicion == Condicion::Base)
            .for_each(|r| r.cpu_pct = 90.0);
        assert!(c.carga_distinta());
        assert!(c.veredicto_texto().contains("menos confiable"));
    }
}
