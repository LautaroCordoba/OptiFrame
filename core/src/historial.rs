//! Historial de pruebas de FPS: cada prueba es un CSV con una columna `FrameTime` (ms) y,
//! cuando se pudo separar, una columna `Fase` (L lobby, P partida, U no se sabe) en
//! `datos/pruebas`. El mismo archivo sirve para exportar: lo abre cualquier planilla. El
//! nombre lleva la fecha, el proceso medido y si la optimización estaba activa.
use crate::error::{AppError, Res};
use crate::lista_blanca::dir_datos;
use crate::metrics::{estadisticas, Stats};
use crate::partida::Fase;
use std::path::PathBuf;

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

/// Comparación automática con y sin optimización entre las sesiones guardadas.
pub fn comparacion(pruebas: &[Prueba]) -> String {
    let de = |con: bool| -> Vec<&Stats> {
        pruebas
            .iter()
            .filter(|p| p.con_optimizacion == Some(con))
            .filter_map(representativa)
            .collect()
    };
    crate::compare::comparar_sesiones(&de(false), &de(true))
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

/// Lee las filas de un CSV de prueba. Sin columna `Fase` (pruebas manuales o viejas) la fase
/// es desconocida. Las filas ilegibles se saltean.
fn leer(texto: &str) -> Vec<(f64, Fase)> {
    texto
        .lines()
        .skip(1)
        .filter_map(|l| {
            let (ms, fase) = l.split_once(',').unwrap_or((l, ""));
            Some((ms.trim().parse().ok()?, Fase::desde_letra(fase)))
        })
        .collect()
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
    let mut v: Vec<Prueba> = std::fs::read_dir(carpeta()?)
        .map_err(AppError::io("leer la carpeta de pruebas"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "csv"))
        .filter_map(|archivo| {
            let nombre = archivo.file_stem()?.to_string_lossy().to_string();
            let (fecha, proceso, con_optimizacion) = partir_nombre(&nombre);
            let muestras = leer(&std::fs::read_to_string(&archivo).ok()?);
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
                archivo,
            })
        })
        .collect();
    v.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    Ok(v)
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
            partir_nombre("20261113-184002_claude"),
            ("20261113-184002", "claude", None)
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
