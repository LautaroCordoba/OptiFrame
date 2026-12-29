//! Historial de pruebas de FPS: cada prueba es un CSV con una columna `FrameTime` (ms) y,
//! cuando se pudo separar, una columna `Fase` (L lobby, P partida, U no se sabe) en
//! `datos/pruebas`. El mismo archivo sirve para exportar: lo abre cualquier planilla. El
//! nombre lleva la fecha, el proceso medido y si la optimización estaba activa.
use crate::error::{AppError, Res};
use crate::lista_blanca::dir_datos;
use crate::metrics::{estadisticas, Stats};
use crate::partida::Fase;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// Una partida cuenta si dura al menos esto (frames): descarta cargas y mapas de un instante.
const MIN_FRAMES_PARTIDA: usize = 600;

/// Números de un tramo de la sesión (todo, solo lobby o solo partida).
#[derive(Clone, Debug, Default)]
pub struct Tramo {
    pub segundos: f64,
    pub stats: Option<Stats>,
}

#[derive(Clone, Debug)]
pub struct Prueba {
    pub archivo: PathBuf,
    /// "2026-11-13 18:40:02", sacada del nombre.
    pub fecha: String,
    pub proceso: String,
    /// `Some(true)`: con la sesión de optimización activa; `None`: no se sabe (prueba manual
    /// o archivo viejo).
    pub con_optimizacion: Option<bool>,
    /// Toda la sesión (lobby y partida juntos).
    pub todo: Tramo,
    pub lobby: Tramo,
    pub partida: Tramo,
    /// Cantidad de partidas jugadas (0 si no se pudo separar).
    pub partidas: usize,
    /// Optimizaciones que estaban en efecto durante la sesión (vacío: ninguna o no se sabe).
    pub optimizaciones: Vec<String>,
    /// Parámetros de lanzamiento que tenía el launcher de Epic (vacío: ninguno o no se sabe).
    pub parametros: String,
}

/// Los números que representan a una sesión: los de la partida; si no se pudo separar el
/// lobby de la partida, los de toda la sesión; una sesión solo de lobby no cuenta.
pub fn representativa(p: &Prueba) -> Option<&Stats> {
    p.partida.stats.as_ref().or_else(|| {
        p.lobby
            .stats
            .is_none()
            .then_some(p.todo.stats.as_ref())
            .flatten()
    })
}

/// Compara dos sesiones elegidas: FPS promedio, 1 % low y 0,1 % low de la partida (o de toda
/// la sesión si no se pudo separar) y qué optimizaciones tenía cada una.
pub fn comparar_pruebas(a: &Prueba, b: &Prueba) -> String {
    let (Some(sa), Some(sb)) = (representativa(a), representativa(b)) else {
        return "Una de las sesiones elegidas no tiene partida para comparar.".into();
    };
    let cambio = |x: f64, y: f64| {
        if x > 0.0 {
            format!("{x:.0} → {y:.0} ({:+.1} %)", (y - x) / x * 100.0)
        } else {
            format!("{x:.0} → {y:.0}")
        }
    };
    let mut t = format!(
        "{} contra {}. FPS promedio {}; 1 % low {}; 0,1 % low {}.",
        a.fecha,
        b.fecha,
        cambio(sa.fps_prom, sb.fps_prom),
        cambio(sa.low1, sb.low1),
        cambio(sa.low01, sb.low01),
    );
    let solo = |de: &Prueba, otra: &Prueba| -> Vec<String> {
        de.optimizaciones
            .iter()
            .filter(|o| !otra.optimizaciones.contains(o))
            .cloned()
            .collect()
    };
    if a.optimizaciones == b.optimizaciones {
        if a.optimizaciones.is_empty() {
            t.push_str(" Ninguna de las dos tenía optimizaciones activas.");
        } else {
            t.push_str(&format!(
                " Las dos tenían las mismas {} optimizaciones.",
                a.optimizaciones.len()
            ));
        }
    } else {
        let (sa_, sb_) = (solo(a, b), solo(b, a));
        t.push_str(&format!(
            " Optimizaciones: la primera tenía {}, la segunda {}.",
            a.optimizaciones.len(),
            b.optimizaciones.len()
        ));
        if !sa_.is_empty() {
            t.push_str(&format!(" Solo en la primera: {}.", sa_.join(", ")));
        }
        if !sb_.is_empty() {
            t.push_str(&format!(" Solo en la segunda: {}.", sb_.join(", ")));
        }
    }
    if a.parametros != b.parametros {
        let ver = |p: &str| {
            if p.is_empty() {
                "ninguno".to_string()
            } else {
                p.to_string()
            }
        };
        t.push_str(&format!(
            " Parámetros de lanzamiento distintos: la primera tenía {}, la segunda {}.",
            ver(&a.parametros),
            ver(&b.parametros)
        ));
    } else if !a.parametros.is_empty() {
        t.push_str(&format!(
            " Los dos con los mismos parámetros de lanzamiento ({}).",
            a.parametros
        ));
    }
    t
}

/// Límite de FPS recomendado según las sesiones medidas: un poco por debajo del promedio que
/// la PC sostiene en partida (95 %, en múltiplos de 5), nunca menos de 60 ni más del doble de
/// los Hz del monitor. Necesita al menos 3 sesiones con partida. Las sesiones que ya jugaron
/// con un límite puesto por el programa no cuentan: si no, cada sesión bajaría el tope un
/// poco más. `None` si faltan datos o si la PC no sostiene ni 60 FPS.
pub fn limite_sugerido(pruebas: &[Prueba], hz: u32) -> Option<u32> {
    let fps: Vec<f64> = pruebas
        .iter()
        .filter(|p| {
            !p.optimizaciones
                .iter()
                .any(|o| o.starts_with("Límite de FPS"))
        })
        .filter_map(|p| p.partida.stats.as_ref().map(|s| s.fps_prom))
        .collect();
    if fps.len() < 3 {
        return None;
    }
    let media = fps.iter().sum::<f64>() / fps.len() as f64;
    let tope = (media * 0.95 / 5.0).floor() as u32 * 5;
    if tope < 60 {
        return None;
    }
    Some(if hz > 1 { tope.min(hz * 2) } else { tope })
}

/// Comparación automática con y sin optimización entre las sesiones guardadas.
pub fn comparacion(pruebas: &[Prueba]) -> String {
    let de = |con: bool| -> Vec<&Stats> {
        pruebas
            .iter()
            .filter(|p| p.con_optimizacion == Some(con))
            .filter_map(representativa)
            .collect()
    };
    let mut t = crate::compare::comparar_sesiones(&de(false), &de(true));
    let mut distintos: Vec<&str> = pruebas
        .iter()
        .filter(|p| p.con_optimizacion.is_some())
        .map(|p| p.parametros.as_str())
        .collect();
    distintos.sort_unstable();
    distintos.dedup();
    if distintos.len() > 1 {
        t.push_str(" Ojo: no todas las sesiones usaron los mismos parámetros de lanzamiento, así que la diferencia puede deberse a eso.");
    }
    t
}

fn carpeta() -> Res<PathBuf> {
    let d = dir_datos()?.join("pruebas");
    std::fs::create_dir_all(&d).map_err(AppError::io("crear la carpeta de pruebas"))?;
    Ok(d)
}

/// Guarda las muestras (tiempo entre frames en ms y fase) y devuelve el archivo creado.
pub fn guardar(
    proceso: &str,
    muestras: &[(f64, Fase)],
    con_optimizacion: Option<bool>,
    optimizaciones: &[String],
    parametros: &str,
) -> Res<PathBuf> {
    let limpio: String = proceso
        .trim_end_matches(".exe")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let etiqueta = match con_optimizacion {
        Some(true) => "_con",
        Some(false) => "_sin",
        None => "",
    };
    let ruta = carpeta()?.join(format!(
        "{}_{limpio}{etiqueta}.csv",
        crate::logger::ahora_archivo()
    ));
    let mut t = String::with_capacity(muestras.len() * 9 + 16);
    if !optimizaciones.is_empty() {
        let lista: Vec<String> = optimizaciones
            .iter()
            .map(|o| o.replace([';', '\n'], ","))
            .collect();
        t.push_str(&format!("# optimizaciones={}\n", lista.join(";")));
    }
    if !parametros.is_empty() {
        t.push_str(&format!(
            "# parametros={}\n",
            parametros.replace(['\n', '\r'], " ")
        ));
    }
    t.push_str("FrameTime,Fase\n");
    for (ms, fase) in muestras {
        t.push_str(&format!("{ms:.3},{}\n", fase.letra()));
    }
    std::fs::write(&ruta, t).map_err(AppError::io("guardar la prueba"))?;
    Ok(ruta)
}

/// "20261113-184002_Proceso_con" -> (fecha, proceso, con optimización).
fn partir_nombre(nombre: &str) -> (&str, &str, Option<bool>) {
    let (fecha, resto) = nombre.split_once('_').unwrap_or((nombre, ""));
    if let Some(p) = resto.strip_suffix("_con") {
        (fecha, p, Some(true))
    } else if let Some(p) = resto.strip_suffix("_sin") {
        (fecha, p, Some(false))
    } else {
        (fecha, resto, None)
    }
}

/// "20261113-184002" -> "2026-11-13 18:40:02".
fn fecha_legible(s: &str) -> String {
    match (
        s.get(0..4),
        s.get(4..6),
        s.get(6..8),
        s.get(9..11),
        s.get(11..13),
        s.get(13..15),
    ) {
        (Some(a), Some(m), Some(d), Some(h), Some(mi), Some(se)) => {
            format!("{a}-{m}-{d} {h}:{mi}:{se}")
        }
        _ => s.to_string(),
    }
}

/// Lee un CSV de prueba: las optimizaciones activas (línea `# optimizaciones=a;b`, si está) y
/// las filas. Sin columna `Fase` (pruebas manuales o viejas) la fase es desconocida. Las filas
/// ilegibles se saltean.
fn leer_con_datos(texto: &str) -> (Vec<(f64, Fase)>, Vec<String>, String) {
    let mut optimizaciones = Vec::new();
    let mut parametros = String::new();
    let mut cuerpo = texto.lines().filter(|l| {
        if let Some(p) = l.strip_prefix("# parametros=") {
            parametros = p.trim().to_string();
            return false;
        }
        if let Some(lista) = l.strip_prefix("# optimizaciones=") {
            optimizaciones = lista
                .split(';')
                .filter(|o| !o.trim().is_empty())
                .map(|o| o.trim().to_string())
                .collect();
            return false;
        }
        !l.starts_with('#')
    });
    cuerpo.next(); // cabecera
    let muestras = cuerpo
        .filter_map(|l| {
            let (ms, fase) = l.split_once(',').unwrap_or((l, ""));
            Some((ms.trim().parse().ok()?, Fase::desde_letra(fase)))
        })
        .collect();
    (muestras, optimizaciones, parametros)
}

#[cfg(test)]
fn leer(texto: &str) -> Vec<(f64, Fase)> {
    leer_con_datos(texto).0
}

fn tramo(muestras: &[(f64, Fase)], solo: Option<Fase>, multiplo_pico: f64) -> Tramo {
    let ft: Vec<f64> = muestras
        .iter()
        .filter(|(_, f)| match solo {
            None => true,
            Some(s) => *f == s,
        })
        .map(|(ms, _)| *ms)
        .collect();
    Tramo {
        segundos: ft.iter().sum::<f64>() / 1000.0,
        stats: estadisticas(&ft, multiplo_pico),
    }
}

/// Partidas distintas: tandas seguidas de frames de partida con duración mínima.
fn contar_partidas(muestras: &[(f64, Fase)]) -> usize {
    let (mut cuenta, mut tanda) = (0, 0usize);
    for (_, f) in muestras {
        if *f == Fase::Partida {
            tanda += 1;
            if tanda == MIN_FRAMES_PARTIDA {
                cuenta += 1;
            }
        } else {
            tanda = 0;
        }
    }
    cuenta
}

fn analizar(muestras: &[(f64, Fase)], multiplo_pico: f64) -> (Tramo, Tramo, Tramo, usize) {
    (
        tramo(muestras, None, multiplo_pico),
        tramo(muestras, Some(Fase::Lobby), multiplo_pico),
        tramo(muestras, Some(Fase::Partida), multiplo_pico),
        contar_partidas(muestras),
    )
}

/// Pruebas guardadas, la más nueva primero. Los archivos ilegibles se omiten.
pub fn listar(multiplo_pico: f64) -> Res<Vec<Prueba>> {
    let archivos: Vec<PathBuf> = std::fs::read_dir(carpeta()?)
        .map_err(AppError::io("leer la carpeta de pruebas"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "csv"))
        .collect();
    // La primera lectura reparte los archivos entre los núcleos; las siguientes solo leen los
    // nuevos o cambiados.
    let hilos = std::thread::available_parallelism().map_or(1, |n| n.get());
    let parte = archivos.len().div_ceil(hilos).max(1);
    let mut v: Vec<Prueba> = std::thread::scope(|s| {
        let hilos: Vec<_> = archivos
            .chunks(parte)
            .map(|c| {
                s.spawn(move || {
                    c.iter()
                        .filter_map(|a| resumen(a, multiplo_pico))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hilos
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    v.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    Ok(v)
}

/// Tamaño, fecha de modificación y múltiplo de pico: si cambia algo, se vuelve a calcular.
type Marca = (u64, SystemTime, u64);

type Resumenes = HashMap<PathBuf, (Marca, Option<Prueba>)>;

static RESUMENES: Mutex<Option<Resumenes>> = Mutex::new(None);

fn resumen(archivo: &Path, multiplo_pico: f64) -> Option<Prueba> {
    let m = std::fs::metadata(archivo).ok()?;
    let marca = (m.len(), m.modified().ok()?, multiplo_pico.to_bits());
    if let Some((vista, p)) = RESUMENES
        .lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .get(archivo)
    {
        if *vista == marca {
            return p.clone();
        }
    }
    let p = analizar_archivo(archivo, multiplo_pico);
    RESUMENES
        .lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .insert(archivo.to_path_buf(), (marca, p.clone()));
    p
}

fn analizar_archivo(archivo: &Path, multiplo_pico: f64) -> Option<Prueba> {
    let nombre = archivo.file_stem()?.to_string_lossy().to_string();
    let (fecha, proceso, con_optimizacion) = partir_nombre(&nombre);
    let (muestras, optimizaciones, parametros) =
        leer_con_datos(&std::fs::read_to_string(archivo).ok()?);
    let (todo, lobby, partida, partidas) = analizar(&muestras, multiplo_pico);
    todo.stats.as_ref()?;
    Some(Prueba {
        fecha: fecha_legible(fecha),
        proceso: proceso.to_string(),
        con_optimizacion,
        todo,
        lobby,
        partida,
        partidas,
        optimizaciones,
        parametros,
        archivo: archivo.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_nombre_lleva_proceso_y_etiqueta() {
        assert_eq!(
            partir_nombre("20261113-184002_Juego-Win64_con"),
            ("20261113-184002", "Juego-Win64", Some(true))
        );
        assert_eq!(
            partir_nombre("20261113-184002_Juego_sin"),
            ("20261113-184002", "Juego", Some(false))
        );
        assert_eq!(
            partir_nombre("20261113-184002_navegador"),
            ("20261113-184002", "navegador", None)
        );
    }

    #[test]
    fn la_fecha_se_lee_del_nombre() {
        assert_eq!(fecha_legible("20261113-184002"), "2026-11-13 18:40:02");
    }

    #[test]
    fn separa_lobby_y_partidas() {
        let mut m = vec![(16.0, Fase::Lobby); 1000];
        m.extend(vec![(8.0, Fase::Partida); 1500]); // partida 1
        m.extend(vec![(16.0, Fase::Lobby); 200]);
        m.extend(vec![(10.0, Fase::Partida); 100]); // un instante: no es una partida
        m.extend(vec![(16.0, Fase::Lobby); 50]);
        m.extend(vec![(8.0, Fase::Partida); 700]); // partida 2
        let (todo, lobby, partida, partidas) = analizar(&m, 2.5);
        assert_eq!(partidas, 2);
        assert!((lobby.segundos - 20.0).abs() < 1e-9);
        let p = partida.stats.unwrap();
        assert_eq!(p.frames, 2300);
        assert!(p.fps_prom > 115.0 && p.fps_prom < 125.0);
        assert_eq!(todo.stats.unwrap().frames, 3550);
    }

    #[test]
    fn las_optimizaciones_van_en_la_cabecera_del_csv() {
        let (m, o, p) = leer_con_datos(
            "# optimizaciones=Sombras (0);Texturas\n# parametros=-NOSPLASH -HIGH\nFrameTime,Fase\n8,P\n16,L\n",
        );
        assert_eq!(m.len(), 2);
        assert_eq!(p, "-NOSPLASH -HIGH");
        assert_eq!(o, vec!["Sombras (0)".to_string(), "Texturas".to_string()]);
        assert!(leer_con_datos("FrameTime,Fase\n8,P\n").1.is_empty());
    }

    fn prueba(fecha: &str, fps: f64, low1: f64, opt: &[&str]) -> Prueba {
        let stats = Stats {
            frames: 1000,
            fps_prom: fps,
            low1,
            low01: low1 - 5.0,
            p99_ms: 20.0,
            mediana_ms: 10.0,
            picos: 0,
        };
        let tramo = Tramo {
            segundos: 100.0,
            stats: Some(stats),
        };
        Prueba {
            archivo: PathBuf::new(),
            fecha: fecha.into(),
            proceso: "Juego".into(),
            con_optimizacion: Some(!opt.is_empty()),
            todo: tramo.clone(),
            lobby: Tramo::default(),
            partida: tramo,
            partidas: 1,
            optimizaciones: opt.iter().map(|o| o.to_string()).collect(),
            parametros: String::new(),
        }
    }

    #[test]
    fn el_limite_sale_de_las_sesiones_sin_limite_previo() {
        let s = |fps: f64| prueba("2026-11-13 20:00:00", fps, 50.0, &[]);
        // Con menos de 3 sesiones no se propone nada.
        assert_eq!(limite_sugerido(&[s(100.0), s(100.0)], 144), None);
        // 95 % del promedio, en múltiplos de 5.
        assert_eq!(
            limite_sugerido(&[s(100.0), s(104.0), s(96.0)], 144),
            Some(95)
        );
        // Nunca más del doble de los Hz.
        assert_eq!(
            limite_sugerido(&[s(400.0), s(400.0), s(400.0)], 60),
            Some(120)
        );
        // Si no sostiene 60, no hay tope que valga.
        assert_eq!(limite_sugerido(&[s(60.0), s(62.0), s(58.0)], 60), None);
        // Las sesiones que ya tenían un tope puesto por el programa no cuentan.
        let con_tope = prueba("x", 70.0, 50.0, &["Límite de FPS"]);
        assert_eq!(limite_sugerido(&[s(100.0), s(100.0), con_tope], 144), None);
    }

    #[test]
    fn compara_dos_sesiones_y_sus_optimizaciones() {
        let sin = prueba("2026-11-13 20:00:00", 100.0, 50.0, &[]);
        let con = prueba("2026-11-13 21:00:00", 120.0, 65.0, &["Sombras", "Texturas"]);
        let t = comparar_pruebas(&sin, &con);
        assert!(t.contains("FPS promedio 100 → 120 (+20.0 %)"), "{t}");
        assert!(t.contains("1 % low 50 → 65 (+30.0 %)"), "{t}");
        assert!(t.contains("la primera tenía 0, la segunda 2"), "{t}");
        assert!(t.contains("Solo en la segunda: Sombras, Texturas"), "{t}");
        let t = comparar_pruebas(&con, &con);
        assert!(
            t.contains("Las dos tenían las mismas 2 optimizaciones"),
            "{t}"
        );
        let mut otra = con.clone();
        otra.parametros = "-NOSPLASH".into();
        let t = comparar_pruebas(&con, &otra);
        assert!(
            t.contains("distintos: la primera tenía ninguno, la segunda -NOSPLASH"),
            "{t}"
        );
        assert!(comparacion(&[con, otra]).contains("no todas las sesiones usaron los mismos"));
    }

    #[test]
    fn el_csv_viejo_sin_fase_es_desconocido() {
        let m = leer("FrameTime\n16.5\n17\nbasura\n");
        assert_eq!(
            m,
            vec![(16.5, Fase::Desconocida), (17.0, Fase::Desconocida)]
        );
        let m = leer("FrameTime,Fase\n8,P\n16,L\n");
        assert_eq!(m, vec![(8.0, Fase::Partida), (16.0, Fase::Lobby)]);
    }
}
