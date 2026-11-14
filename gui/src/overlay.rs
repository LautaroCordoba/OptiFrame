//! Medición automática de la sesión de juego y contador de FPS en pantalla.
//!
//! Mientras Fortnite está abierto se miden sus FPS de principio a fin con el medidor ETW del
//! núcleo (pasivo, consumo casi nulo; nunca toca el proceso del juego). Al cerrarlo, la sesión
//! completa queda guardada en el historial. El contador chico en pantalla se muestra solo si
//! la ventana del juego está visible y NO está en pantalla completa (sobre pantalla completa
//! Windows no deja dibujar ventanas ajenas de forma confiable).
use crate::ui::Overlay;
use crate::{Orden, SESION};
use brouken_core::partida::{Detector, Fase};
use brouken_core::{etw, historial, logger, metrics, processes};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

/// Segundos de historia para el 1 % low del contador.
const VENTANA_S: usize = 30;
/// Una sesión con menos frames que esto (abrir y cerrar enseguida) no se guarda.
const MIN_FRAMES: usize = 600;
/// Medir cada sesión automáticamente (casilla de Configuración).
pub static MEDIR: AtomicBool = AtomicBool::new(true);
/// Mostrar el contador en pantalla cuando se puede (casilla de Configuración).
pub static ACTIVO: AtomicBool = AtomicBool::new(true);

thread_local! {
    // Solo se toca desde el hilo de eventos de Slint.
    static VENTANA: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pantalla {
    /// Sin ventana visible (cargando, minimizada u oculta).
    Oculta,
    Ventana,
    Completa,
}

struct Busca<'a> {
    pids: &'a [u32],
    estado: Pantalla,
}

unsafe extern "system" fn revisar(h: HWND, l: LPARAM) -> BOOL {
    // SAFETY: `l` es el `Busca` de `pantalla_del_juego`, vivo mientras dura EnumWindows.
    let b = &mut *(l as *mut Busca);
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if !b.pids.contains(&pid) || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
        return 1;
    }
    let mut r: RECT = zeroed();
    // Las ventanas auxiliares chicas (EAC, splash) no cuentan.
    if GetWindowRect(h, &mut r) == 0 || r.right - r.left < 400 || r.bottom - r.top < 300 {
        return 1;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    let completa = GetMonitorInfoW(m, &mut mi) != 0
        && r.left <= mi.rcMonitor.left
        && r.top <= mi.rcMonitor.top
        && r.right >= mi.rcMonitor.right
        && r.bottom >= mi.rcMonitor.bottom;
    b.estado = if completa {
        Pantalla::Completa
    } else {
        Pantalla::Ventana
    };
    0
}

fn pantalla_del_juego(pids: &[u32]) -> Pantalla {
    let mut b = Busca {
        pids,
        estado: Pantalla::Oculta,
    };
    // SAFETY: el puntero a `b` solo se usa dentro de EnumWindows, que es síncrono.
    unsafe { EnumWindows(Some(revisar), &mut b as *mut Busca as LPARAM) };
    b.estado
}

/// Sin foco y transparente al mouse: el juego sigue recibiendo todos los clics y teclas.
fn pasar_clics() {
    let titulo: Vec<u16> = "BroukenFPS overlay".encode_utf16().chain(Some(0)).collect();
    // SAFETY: título terminado en 0; solo se cambian los estilos extendidos de nuestra ventana.
    unsafe {
        let h = FindWindowW(null(), titulo.as_ptr());
        if !h.is_null() {
            let estilo = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let extra = (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, estilo | extra);
        }
    }
}

fn mostrar() {
    let _ = slint::invoke_from_event_loop(|| {
        VENTANA.with(|v| {
            let mut v = v.borrow_mut();
            if v.is_some() {
                return;
            }
            if let Ok(o) = Overlay::new() {
                o.window()
                    .set_position(slint::PhysicalPosition::new(16, 16));
                if o.show().is_ok() {
                    slint::Timer::single_shot(Duration::from_millis(300), pasar_clics);
                    *v = Some(o);
                }
            }
        });
    });
}

fn ocultar() {
    let _ = slint::invoke_from_event_loop(|| {
        VENTANA.with(|v| {
            if let Some(o) = v.borrow_mut().take() {
                let _ = o.hide();
            }
        });
    });
}

fn actualizar(fps: String, low: String) {
    let _ = slint::invoke_from_event_loop(move || {
        VENTANA.with(|v| {
            if let Some(o) = v.borrow().as_ref() {
                o.set_fps(fps.into());
                o.set_low(low.into());
            }
        });
    });
}

/// Hilo permanente: cada 3 s mira si el juego está abierto (solo lista procesos) y, si lo
/// está, mide toda la sesión en vivo. Al cerrarse el juego guarda la sesión en el historial
/// y le avisa a la ventana para que refresque la lista. Todo queda en el log del programa.
pub fn vigilar(multiplo_pico: f64, tx: Sender<Orden>) {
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
        let mut ultimos: VecDeque<Vec<f64>> = VecDeque::new();
        let (mut segundo, mut con_optimizacion, mut visible) =
            (0u32, SESION.load(Ordering::Relaxed), false);
        let mut optimizaciones = crate::optimizaciones_activas();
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
            let fps = nuevos.len();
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
            ultimos.push_back(nuevos);
            if ultimos.len() > VENTANA_S {
                ultimos.pop_front();
            }
            let mostrar_ahora =
                ACTIVO.load(Ordering::Relaxed) && pantalla_del_juego(&pids) == Pantalla::Ventana;
            if mostrar_ahora {
                let todos: Vec<f64> = ultimos.iter().flatten().copied().collect();
                let low = metrics::estadisticas(&todos, multiplo_pico)
                    .map_or("--".to_string(), |s| format!("{:.0}", s.low1));
                if !visible {
                    mostrar();
                    visible = true;
                }
                actualizar(fps.to_string(), low);
            } else if visible {
                ocultar();
                visible = false;
            }
            if !(MEDIR.load(Ordering::Relaxed) && processes::juego_abierto().unwrap_or(false)) {
                break;
            }
        }
        if visible {
            ocultar();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_procesos_no_hay_ventana() {
        assert_eq!(pantalla_del_juego(&[]), Pantalla::Oculta);
    }

    /// Prueba manual: con la app de Claude abierta en ventana (no en pantalla completa)
    /// `cargo test -p brouken-gui ventana_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ventana_real() {
        let pids = etw::pids_de("claude.exe");
        println!("pids {pids:?} -> {:?}", pantalla_del_juego(&pids));
        assert_ne!(pantalla_del_juego(&pids), Pantalla::Oculta);
    }
}
