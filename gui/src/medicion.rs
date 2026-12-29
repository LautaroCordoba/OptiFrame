//! Medición automática de la sesión de juego.
//!
//! Mientras Fortnite está abierto se miden sus FPS de principio a fin con el medidor ETW del
//! núcleo (pasivo, consumo casi nulo; nunca toca el proceso del juego). Al cerrarlo, la sesión
//! completa queda guardada en el historial, separada en lobby y partida con el log del juego.
use crate::{Orden, SESION};
use optiframe_core::partida::{Detector, Fase};
use optiframe_core::{etw, historial, launcher, logger, processes};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// Una sesión con menos frames que esto (abrir y cerrar enseguida) no se guarda.
const MIN_FRAMES: usize = 600;
/// Medir cada sesión automáticamente (casilla de Configuración).
pub static MEDIR: AtomicBool = AtomicBool::new(true);

/// Hilo permanente: cada 3 s mira si el juego está abierto (solo lista procesos) y, si lo
/// está, mide toda la sesión. Al cerrarse el juego guarda la sesión en el historial y le avisa
/// a la ventana para que refresque la lista. Todo queda en el log del programa.
pub fn vigilar(tx: Sender<Orden>) {
    loop {
        std::thread::sleep(Duration::from_secs(3));
        if !MEDIR.load(Ordering::Relaxed) {
            continue;
        }
        let pids = etw::pids_de(processes::JUEGO);
        if pids.is_empty() {
            continue;
        }
        let captura = match etw::Captura::iniciar() {
            Ok(c) => c,
            Err(e) => {
                logger::log(
                    "ADVERTENCIA",
                    &format!("Medición: no se pudo iniciar el medidor: {e}"),
                );
                // Sin permisos o sin sesión ETW: no insistir cada 3 s.
                std::thread::sleep(Duration::from_secs(60));
                continue;
            }
        };
        logger::log("OK", "Medición: el juego está abierto, se mide la sesión");
        let mut sesion: Vec<(f64, Fase)> = Vec::new();
        let mut detector = Detector::nuevo();
        let (mut segundo, mut con_optimizacion) = (0u32, SESION.load(Ordering::Relaxed));
        let mut optimizaciones = crate::optimizaciones_activas();
        let parametros = launcher::parametros_actuales().unwrap_or_default();
        let (mut total, mut ultima_fase) = (0usize, Fase::Carga);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let nuevos = captura.tomar_el_mejor(&pids);
            segundo += 1;
            total += nuevos.len();
            // Tras unos segundos ya se sabe si la sesión de optimización estaba activa.
            if segundo == 10 {
                con_optimizacion = SESION.load(Ordering::Relaxed);
                optimizaciones = crate::optimizaciones_activas();
            }
            if segundo == 60 && total == 0 {
                logger::log(
                    "ADVERTENCIA",
                    &format!(
                        "Medición: en 60 s no llegó ningún frame del juego (eventos recibidos: {:?})",
                        captura.eventos(&pids)
                    ),
                );
            }
            // Lobby o partida según el log del juego; los frames de carga no se cuentan.
            let fase = detector.sondear();
            if fase != ultima_fase {
                logger::log(
                    "OK",
                    &format!("Medición: fase {fase:?} (a los {segundo} s)"),
                );
                ultima_fase = fase;
            }
            if fase != Fase::Carga {
                sesion.extend(nuevos.iter().map(|ms| (*ms, fase)));
            }
            if !(MEDIR.load(Ordering::Relaxed) && processes::juego_abierto().unwrap_or(false)) {
                break;
            }
        }
        let eventos = captura.eventos(&pids);
        drop(captura);
        let partida = sesion.iter().filter(|(_, f)| *f == Fase::Partida).count();
        let resumen = format!(
            "{} s medidos, {total} frames recibidos, {} guardables ({partida} de partida), eventos {eventos:?}",
            segundo,
            sesion.len()
        );
        if sesion.len() < MIN_FRAMES {
            logger::log(
                "ADVERTENCIA",
                &format!("Medición: sesión no guardada (muy pocos frames): {resumen}"),
            );
            continue;
        }
        match historial::guardar(
            processes::JUEGO,
            &sesion,
            Some(con_optimizacion),
            &optimizaciones,
            &parametros,
        ) {
            Ok(_) => {
                logger::log(
                    "OK",
                    &format!("Medición: sesión guardada en el historial: {resumen}"),
                );
                let _ = tx.send(Orden::CargarPruebas);
            }
            Err(e) => logger::log(
                "ERROR",
                &format!("Medición: no se pudo guardar la sesión: {e}"),
            ),
        }
    }
}
