//! BroukenFPS, interfaz gráfica. Subsistema de ventanas: sin consola, de modo que el
//! proceso vigía (`--watchdog`) y la recuperación (`--recover`) nunca muestran nada.
//!
//! El trabajo lento (diagnóstico, punto de restauración, mediciones) corre en un hilo
//! aparte y le manda los resultados a la ventana. La seguridad (journal, vigía,
//! restauración) vive en `brouken_core` y no depende de que la ventana responda.
#![windows_subsystem = "windows"]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod animacion;
mod ascii;
mod bandeja;
mod motor;
mod overlay;
mod simulado;

use brouken_core::session::{self, Backend};
use brouken_core::sistema::SistemaReal;
use brouken_core::{admin, historial, lista_blanca, logger, processes, watchdog, VERSION};
use motor::{Fin, Motor};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, VecModel};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

// El código que genera Slint usa unwrap(): la regla del proyecto no aplica ahí.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}
use ui::*;

/// Hay ajustes aplicados (la ventana pide confirmación para cerrarse y se vigila el juego).
static SESION: AtomicBool = AtomicBool::new(false);
/// Nombres de las optimizaciones en efecto en la sesión activa (para anotarlas en el historial).
static OPTIMIZACIONES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Optimizaciones activas ahora mismo (vacío sin sesión).
pub fn optimizaciones_activas() -> Vec<String> {
    OPTIMIZACIONES.lock().map(|v| v.clone()).unwrap_or_default()
}

fn real() -> Box<dyn Backend> {
    Box::new(SistemaReal)
}

enum Orden {
    Diagnosticar,
    /// Lista de optimizaciones sin aplicar nada (se muestran como inactivas).
    Catalogo,
    /// `abrir`: al terminar de aplicar, abrir Fortnite.
    VistaPrevia {
        abrir: bool,
    },
    AbrirJuego,
    Reintentar,
    Cancelar,
    Aplicar(Vec<String>),
    Detener,
    Revertir,
    JuegoArranco,
    JuegoCerro,
    /// Abre Fortnite sin optimizar, para tener sesiones base con las que comparar.
    JugarSinOptimizar,
    GuardarMinimizar(bool),
    GuardarOverlay(bool),
    GuardarMedirSesion(bool),
    GuardarNvidia(bool),
    CargarPruebas,
    /// Marca o desmarca una sesión de la lista para compararla con otra.
    ElegirPrueba(usize),
    AbrirPruebas,
}

/// "52 min" o "40 s".
fn minutos(segundos: f64) -> String {
    if segundos >= 60.0 {
        format!("{:.0} min", segundos / 60.0)
    } else {
        format!("{segundos:.0} s")
    }
}

/// "2 partidas (41 min)".
fn plural(n: usize, uno: &str, varios: &str, tramo: &historial::Tramo) -> String {
    format!(
        "{} {} ({})",
        n.max(1),
        if n <= 1 { uno } else { varios },
        minutos(tramo.segundos)
    )
}

fn modelo<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn filas(v: &[motor::Fila]) -> ModelRc<Fila> {
    modelo(
        v.iter()
            .map(|f| Fila {
                ajuste: f.ajuste.as_str().into(),
                antes: f.antes.as_str().into(),
                despues: f.despues.as_str().into(),
                evidencia: f.evidencia.as_str().into(),
            })
            .collect(),
    )
}

fn optims(v: &[motor::Optimizacion]) -> ModelRc<Optim> {
    use motor::{Efecto, Fase};
    modelo(
        v.iter()
            .map(|o| {
                let (fase, motivo) = match &o.fase {
                    Fase::Inactiva => ("inactiva", ""),
                    Fase::Aplicada => ("aplicada", ""),
                    Fase::YaEstaba => ("ya", ""),
                    Fase::NoAplicada(m) => ("no", m.as_str()),
                };
                Optim {
                    nombre: o.nombre.as_str().into(),
                    detalle: o.detalle.as_str().into(),
                    evidencia: o.evidencia.as_str().into(),
                    fase: fase.into(),
                    al_abrir: o.efecto == Efecto::AlAbrirJuego,
                    motivo: motivo.into(),
                }
            })
            .collect(),
    )
}

/// Resumen de la lista: cuántas están activas y cuántas esperan a que se abra el juego.
fn resumen(app: &App) -> String {
    let e = app.global::<Estado>();
    let jugando = e.get_juego_abierto();
    let (mut activas, mut esperando, mut no, mut listas) = (0, 0, 0, 0);
    for o in e.get_optimizaciones().iter() {
        match o.fase.as_str() {
            "no" => no += 1,
            "inactiva" => listas += 1,
            "aplicada" if o.al_abrir && !jugando => esperando += 1,
            _ => activas += 1,
        }
    }
    let mut t = if e.get_sesion_activa() {
        match esperando {
            0 => format!("{activas} activas"),
            n => format!("{activas} activas · {n} esperando que se abra el juego"),
        }
    } else {
        format!("{} para aplicar al iniciar la sesión", listas + activas)
    };
    if no > 0 {
        t.push_str(&format!(" · {no} no aplicadas"));
    }
    t
}

/// Publica la lista de optimizaciones y su resumen.
fn publicar(app: &App, lista: &[motor::Optimizacion]) {
    let e = app.global::<Estado>();
    e.set_optimizaciones(optims(lista));
    e.set_optim_resumen(resumen(app).into());
}

/// Hilo de trabajo: dueño del motor. Recibe órdenes y publica resultados en la ventana.
struct Trabajador {
    motor: Box<dyn Motor>,
    ui: slint::Weak<App>,
    /// Abrir Fortnite en cuanto termine de aplicar.
    abrir_al_aplicar: bool,
    /// Sesiones del historial tal como se ven en la lista, y las dos elegidas para comparar.
    pruebas: Vec<historial::Prueba>,
    elegidas: Vec<usize>,
}

impl Trabajador {
    fn en_ui(&self, f: impl FnOnce(&App) + Send + 'static) {
        let _ = self.ui.upgrade_in_event_loop(move |app| f(&app));
    }

    fn ocupado(&self, v: bool) {
        self.en_ui(move |app| app.global::<Estado>().set_ocupado(v));
    }

    fn mensaje(&self, texto: String, error: bool) {
        if error && !texto.is_empty() {
            logger::log("ADVERTENCIA", &texto);
        }
        self.en_ui(move |app| {
            let e = app.global::<Estado>();
            e.set_mensaje(texto.into());
            e.set_mensaje_error(error);
        });
    }

    fn atender(&mut self, orden: Orden) {
        self.ocupado(true);
        match orden {
            Orden::Diagnosticar => self.diagnosticar(),
            Orden::Catalogo => self.catalogo(),
            Orden::VistaPrevia { abrir } => {
                self.abrir_al_aplicar = abrir;
                self.vista_previa();
            }
            Orden::AbrirJuego => self.abrir_juego(),
            Orden::Reintentar => self.vista_previa(),
            Orden::Cancelar => {
                self.abrir_al_aplicar = false;
            }
            Orden::Aplicar(modulos) => self.aplicar(modulos),
            Orden::Detener => {
                let fin = self.motor.detener();
                self.tras_detener(fin);
            }
            Orden::Revertir => match self.motor.revertir() {
                Ok(fin) => self.tras_detener(fin),
                Err(m) => self.mensaje(m, true),
            },
            Orden::JuegoArranco => self.motor.juego_arranco(),
            // Al cerrarse el juego la sesión termina sola: todo vuelve a su estado original.
            Orden::JuegoCerro => {
                if SESION.load(Ordering::Relaxed) {
                    let fin = self.motor.detener();
                    self.tras_detener(fin);
                }
            }
            Orden::JugarSinOptimizar => self.jugar_sin_optimizar(),
            Orden::GuardarMinimizar(v) => {
                self.motor.config().minimizar_sola = v;
                self.motor.guardar_config();
            }
            Orden::CargarPruebas => self.publicar_pruebas(),
            Orden::ElegirPrueba(i) => {
                if i < self.pruebas.len() {
                    if let Some(pos) = self.elegidas.iter().position(|e| *e == i) {
                        self.elegidas.remove(pos);
                    } else {
                        if self.elegidas.len() == 2 {
                            self.elegidas.remove(0);
                        }
                        self.elegidas.push(i);
                    }
                    self.pintar_pruebas();
                }
            }
            Orden::AbrirPruebas => {
                if let Ok(d) = lista_blanca::dir_datos() {
                    let _ = std::process::Command::new("explorer")
                        .arg(d.join("pruebas"))
                        .spawn();
                }
            }
            Orden::GuardarNvidia(v) => {
                self.motor.config().nvidia = v;
                self.motor.guardar_config();
                // La lista de optimizaciones refleja el cambio (si no hay sesión en curso).
                if !SESION.load(Ordering::Relaxed) {
                    self.catalogo();
                }
            }
            Orden::GuardarMedirSesion(v) => {
                overlay::MEDIR.store(v, Ordering::Relaxed);
                self.motor.config().medir_sesion = v;
                self.motor.guardar_config();
            }
            Orden::GuardarOverlay(v) => {
                overlay::ACTIVO.store(v, Ordering::Relaxed);
                self.motor.config().overlay = v;
                self.motor.guardar_config();
            }
        }
        self.ocupado(false);
    }

    /// Vuelve a leer el historial y lo muestra.
    fn publicar_pruebas(&mut self) {
        let multiplo = self.motor.config().multiplo_pico;
        // Solo las sesiones que tienen números que mostrar, en el mismo orden que la lista.
        self.pruebas = historial::listar(multiplo)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| historial::representativa(p).is_some())
            .collect();
        self.elegidas.clear();
        self.pintar_pruebas();
    }

    /// Publica la lista, la comparación con y sin optimización y la de las dos elegidas.
    fn pintar_pruebas(&mut self) {
        let comparacion = historial::comparacion(&self.pruebas);
        let elegida = match self.elegidas.as_slice() {
            [a, b] => historial::comparar_pruebas(&self.pruebas[*a], &self.pruebas[*b]),
            _ => String::new(),
        };
        let cuantas = self.elegidas.len() as i32;
        let filas: Vec<_> = self
            .pruebas
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                // Los números grandes son los de la partida; si no se pudo separar (o no hubo
                // partida) son los de toda la sesión.
                let s = historial::representativa(p)?;
                let detalle = match &p.partida.stats {
                    Some(_) => format!(
                        "{} · lobby {}",
                        plural(p.partidas, "partida", "partidas", &p.partida),
                        minutos(p.lobby.segundos)
                    ),
                    None if p.lobby.stats.is_some() => {
                        format!("solo lobby, {}", minutos(p.todo.segundos))
                    }
                    None => minutos(p.todo.segundos),
                };
                let nombre = if p.proceso.starts_with("FortniteClient") {
                    "Fortnite"
                } else {
                    p.proceso.as_str()
                };
                let etiqueta = match (p.con_optimizacion, p.optimizaciones.len()) {
                    (Some(true), 0) => " · con optimización".to_string(),
                    (Some(true), n) => format!(" · con {n} optimizaciones"),
                    (Some(false), _) => " · sin optimización".to_string(),
                    (None, _) => String::new(),
                };
                Some((
                    p.fecha.clone(),
                    format!("{nombre} · {detalle}{etiqueta}"),
                    format!("{:.0}", s.fps_prom),
                    format!("{:.0}", s.low1),
                    format!("{:.0}", s.low01),
                    self.elegidas.contains(&i),
                ))
            })
            .collect();
        self.en_ui(move |app| {
            let e = app.global::<Estado>();
            e.set_comparacion(comparacion.into());
            e.set_comparacion_elegida(elegida.into());
            e.set_elegidas(cuantas);
            let v: Vec<Prueba> = filas
                .into_iter()
                .map(|(fecha, info, fps, low, low01, seleccionada)| Prueba {
                    fecha: fecha.into(),
                    info: info.into(),
                    fps: fps.into(),
                    low: low.into(),
                    low01: low01.into(),
                    seleccionada,
                })
                .collect();
            e.set_pruebas(modelo(v));
        });
    }

    fn diagnosticar(&mut self) {
        match self.motor.diagnosticar() {
            Ok(d) => self.en_ui(move |app| {
                let (e, ic) = (app.global::<Estado>(), app.global::<Iconos>());
                let ficha: Vec<Dato> = d
                    .ficha
                    .iter()
                    .map(|(etiqueta, valor)| Dato {
                        icono: match etiqueta.as_str() {
                            "Procesador" => ic.get_cpu(),
                            "Tarjeta de video" => ic.get_video(),
                            "Memoria" => ic.get_memoria(),
                            "Disco del juego" => ic.get_disco(),
                            "Windows" => ic.get_windows(),
                            _ => ic.get_rayo(),
                        },
                        etiqueta: etiqueta.as_str().into(),
                        valor: valor.as_str().into(),
                    })
                    .collect();
                e.set_avisos(modelo(
                    d.avisos
                        .iter()
                        .map(|(alerta, t)| Aviso {
                            alerta: *alerta,
                            texto: t.as_str().into(),
                        })
                        .collect(),
                ));
                e.set_ficha(modelo(ficha));
                e.set_perfil(d.perfil.into());
                e.set_diag_listo(true);
            }),
            Err(m) => self.mensaje(m, true),
        }
    }

    /// Lee la configuración y publica todas las optimizaciones como inactivas.
    fn catalogo(&mut self) {
        match self.motor.catalogo() {
            Ok(lista) => self.en_ui(move |app| publicar(app, &lista)),
            Err(m) => self.mensaje(m, true),
        }
    }

    /// Le pide al launcher que abra Fortnite y espera hasta 90 s a que aparezca.
    fn abrir_juego(&mut self) {
        if let Err(m) = self.motor.abrir_juego() {
            return self.mensaje(m, true);
        }
        if self.motor.demo() {
            return self.en_ui(|app| app.global::<Estado>().set_juego_abierto(true));
        }
        self.en_ui(|app| {
            let e = app.global::<Estado>();
            e.set_abriendo(true);
            e.set_mensaje("".into());
        });
        let ui = self.ui.clone();
        std::thread::spawn(move || {
            let visto = (0..45).any(|_| {
                let abierto = processes::juego_abierto().unwrap_or(false);
                if !abierto {
                    std::thread::sleep(Duration::from_secs(2));
                }
                abierto
            });
            let _ = ui.upgrade_in_event_loop(move |app| {
                let e = app.global::<Estado>();
                e.set_abriendo(false);
                if !visto {
                    e.set_mensaje("Fortnite no se abrió. Abrilo desde el launcher de Epic.".into());
                    e.set_mensaje_error(true);
                }
            });
        });
    }

    /// Abre Fortnite sin aplicar nada: esa sesión queda guardada como "sin optimización".
    fn jugar_sin_optimizar(&mut self) {
        if processes::juego_o_launcher_abierto() {
            self.mensaje("Cerrando Fortnite y el launcher de Epic…".into(), false);
            let quedan = processes::cerrar_juego_y_launcher();
            if !quedan.is_empty() {
                return self.mensaje(
                    format!(
                        "No se pudo cerrar {}. Cerralo a mano y volvé a probar.",
                        quedan.join(" y ")
                    ),
                    true,
                );
            }
        }
        // Con una sesión optimizada activa, primero se restaura todo.
        if SESION.load(Ordering::Relaxed) {
            let fin = self.motor.detener();
            self.tras_detener(fin);
            if SESION.load(Ordering::Relaxed) {
                return;
            }
        }
        self.abrir_juego();
    }

    fn vista_previa(&mut self) {
        // "Abrir Fortnite" con el juego o el launcher abiertos: se cierran para abrirlos de cero.
        if self.abrir_al_aplicar && processes::juego_o_launcher_abierto() {
            self.mensaje("Cerrando Fortnite y el launcher de Epic…".into(), false);
            let quedan = processes::cerrar_juego_y_launcher();
            if !quedan.is_empty() {
                self.abrir_al_aplicar = false;
                return self.mensaje(
                    format!(
                        "No se pudo cerrar {}. Cerralo a mano y volvé a tocar Abrir Fortnite.",
                        quedan.join(" y ")
                    ),
                    true,
                );
            }
        }
        match self.motor.vista_previa() {
            // Hardware y perfil validados: se aplica directo, sin diálogo. La lista de
            // optimizaciones ya muestra qué cambia.
            Ok(v) if v.automatico => {
                if let Some(motivo) = v.bloqueo.filter(|b| !b.is_empty()) {
                    return self.mensaje(motivo, true);
                }
                let perfil = v.perfil;
                self.en_ui(move |app| app.global::<Estado>().set_perfil(perfil.into()));
                self.aplicar(v.modulos);
            }
            Ok(v) => self.en_ui(move |app| {
                let e = app.global::<Estado>();
                e.set_vp_filas(filas(&v.filas));
                e.set_perfil(v.perfil.into());
                e.set_vp_alertas(modelo(
                    v.alertas.iter().map(|a| a.as_str().into()).collect(),
                ));
                e.set_vp_bloqueo(v.bloqueo.unwrap_or_default().into());
                // Hardware o perfil no validado: confirmación módulo por módulo obligatoria.
                e.set_vp_por_modulo(!v.automatico);
                e.set_vp_modulos(modelo(
                    v.modulos
                        .iter()
                        .map(|m| Opcion {
                            nombre: m.as_str().into(),
                            activo: true,
                        })
                        .collect(),
                ));
                e.set_mensaje("".into());
                e.set_vp_visible(true);
            }),
            Err(m) => self.mensaje(m, true),
        }
    }

    fn aplicar(&mut self, modulos: Vec<String>) {
        match self.motor.aplicar(&modulos) {
            Ok(inicio) => {
                SESION.store(true, Ordering::Relaxed);
                if let Ok(mut v) = OPTIMIZACIONES.lock() {
                    *v = inicio
                        .optimizaciones
                        .iter()
                        .filter(|o| matches!(o.fase, motor::Fase::Aplicada | motor::Fase::YaEstaba))
                        .map(|o| o.nombre.clone())
                        .collect();
                }
                self.en_ui(move |app| {
                    let e = app.global::<Estado>();
                    e.set_vigia(inicio.vigia);
                    e.set_sesion_activa(true);
                    e.set_vp_visible(false);
                    e.set_pagina(0);
                    e.set_mensaje(inicio.avisos.join(" ").into());
                    e.set_mensaje_error(!inicio.avisos.is_empty());
                    publicar(app, &inicio.optimizaciones);
                    bandeja::icono(true);
                });
                if std::mem::take(&mut self.abrir_al_aplicar) {
                    self.abrir_juego();
                }
            }
            // Si hay diálogo abierto el error se ve ahí; si se aplicó directo, en la pantalla.
            Err(m) => {
                self.abrir_al_aplicar = false;
                let texto = m.clone();
                self.en_ui(move |app| app.global::<Estado>().set_vp_bloqueo(texto.into()));
                self.mensaje(m, true);
            }
        }
    }

    fn tras_detener(&mut self, fin: Fin) {
        if !fin.pendientes.is_empty() {
            return self.mensaje(
                format!(
                    "Falta restaurar: {}. Cerrá Fortnite y volvé a tocar Detener. Si cerrás el programa, el vigía lo restaura cuando el juego se cierre.",
                    fin.pendientes.join(", ")
                ),
                true,
            );
        }
        SESION.store(false, Ordering::Relaxed);
        if let Ok(mut v) = OPTIMIZACIONES.lock() {
            v.clear();
        }
        let mut texto = match fin.restaurados {
            0 => "No había nada que restaurar: el sistema está en su estado original.".to_string(),
            n => format!("Se restauró el estado original ({n} ajustes)."),
        };
        for c in &fin.conservados {
            texto.push_str(&format!(
                " {c}: lo cambiaste durante la sesión y se conservó tu valor."
            ));
        }
        self.en_ui(move |app| {
            let e = app.global::<Estado>();
            e.set_sesion_activa(false);
            e.set_juego_abierto(false);
            e.set_abriendo(false);
            e.set_mensaje(texto.into());
            e.set_mensaje_error(false);
            bandeja::icono(false);
            bandeja::prioridad_baja(false);
        });
        // Vuelven a figurar todas como inactivas.
        self.catalogo();
    }
}

fn trabajar(rx: Receiver<Orden>, mut t: Trabajador) {
    for orden in rx {
        t.atender(orden);
    }
}

/// Vigila al juego listando procesos cada 5 s, sin abrir handles al juego.
fn vigilar(tx: Sender<Orden>, ui: slint::Weak<App>) {
    let mut visto = false;
    loop {
        std::thread::sleep(Duration::from_secs(5));
        if !SESION.load(Ordering::Relaxed) {
            visto = false;
            continue;
        }
        let abierto = processes::juego_abierto().unwrap_or(false);
        if abierto == visto {
            continue;
        }
        visto = abierto;
        let _ = tx.send(if abierto {
            Orden::JuegoArranco
        } else {
            Orden::JuegoCerro
        });
        let _ = ui.upgrade_in_event_loop(move |app| {
            let e = app.global::<Estado>();
            e.set_juego_abierto(abierto);
            if abierto {
                e.set_abriendo(false);
            }
            // Las optimizaciones que esperaban al juego pasan a "activas en el juego".
            e.set_optim_resumen(resumen(&app).into());
            bandeja::prioridad_baja(abierto);
            if !abierto {
                // Reaparece sin activarse: no le quita el foco a lo que esté usando.
                bandeja::mostrar(false);
                animacion::iniciar(app.as_weak());
            } else {
                // Con el juego abierto no se anima nada: todo el procesador es del juego.
                animacion::parar();
                if e.get_minimizar_sola() {
                    bandeja::ocultar();
                }
            }
        });
    }
}

fn instalar_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        // Solo el nombre del archivo fuente: la ruta completa es del equipo donde se compiló.
        let lugar = info
            .location()
            .map(|l| {
                let archivo = Path::new(l.file())
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string());
                format!("{}:{}", archivo.unwrap_or_default(), l.line())
            })
            .unwrap_or_default();
        let reporte = format!("{} BroukenFPS {VERSION} panic en {lugar}", logger::ahora());
        logger::log("ERROR", &reporte);
        if let Ok(d) = lista_blanca::dir_datos() {
            let _ = std::fs::write(d.join("panic.txt"), &reporte);
        }
        session::restore_all();
    }));
}

/// Guarda la ventana como imagen BMP. Solo para revisar el diseño con `--demo`.
fn capturar(app: &App, ruta: &str) {
    let Ok(img) = app.window().take_snapshot() else {
        return;
    };
    let (w, h) = (img.width(), img.height());
    let mut bmp = Vec::with_capacity(54 + (w * h * 4) as usize);
    bmp.extend(b"BM");
    bmp.extend((54 + w * h * 4).to_le_bytes());
    bmp.extend([0u8; 4]);
    bmp.extend(54u32.to_le_bytes());
    bmp.extend(40u32.to_le_bytes());
    bmp.extend((w as i32).to_le_bytes());
    bmp.extend((-(h as i32)).to_le_bytes()); // alto negativo: filas de arriba hacia abajo
    bmp.extend(1u16.to_le_bytes());
    bmp.extend(32u16.to_le_bytes());
    bmp.extend([0u8; 24]);
    for p in img.as_slice() {
        bmp.extend([p.b, p.g, p.r, 255]);
    }
    let _ = std::fs::write(ruta, bmp);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let valor = |nombre: &str| {
        args.iter()
            .position(|a| a == nombre)
            .map(|i| args.get(i + 1).cloned().unwrap_or_default())
    };

    // Proceso vigía: sin ventana ni interacción.
    if let Some(pid) = valor("--watchdog") {
        if let Ok(pid) = pid.parse() {
            watchdog::ejecutar(pid, real);
        }
        return;
    }
    instalar_panic_hook();
    let escena = valor("--demo");
    let demo = escena.is_some();

    let mut inicio = String::new();
    if !demo {
        if !admin::es_admin() {
            return bandeja::error_fatal("Se necesitan privilegios de administrador. Abrí el programa con \"Ejecutar como administrador\".");
        }
        // Cierre sucio de una sesión anterior: restaurar PRIMERO.
        match watchdog::recuperar(real, false) {
            Ok(true) => inicio = "Se encontró una sesión anterior que no se cerró bien y se restauró el estado original.".into(),
            Ok(false) => {}
            Err(e) => inicio = format!("Sesión anterior: {e}. Cerrá Fortnite y tocá Revertir ahora."),
        }
        if valor("--recover").is_some() {
            return;
        }
    }

    let app = match App::new() {
        Ok(a) => a,
        Err(e) => return bandeja::error_fatal(&format!("No se pudo abrir la ventana: {e}")),
    };
    let _guardia = session::Guardia;
    let (tx, rx) = channel::<Orden>();
    let mut motor: Box<dyn Motor> = if demo {
        Box::new(simulado::MotorSimulado::default())
    } else {
        Box::new(motor::MotorReal::nuevo())
    };

    let e = app.global::<Estado>();
    e.set_demo(demo);
    e.set_minimizar_sola(motor.config().minimizar_sola);
    e.set_overlay(motor.config().overlay);
    e.set_medir_sesion(motor.config().medir_sesion);
    e.set_nvidia(motor.config().nvidia);
    overlay::ACTIVO.store(motor.config().overlay, Ordering::Relaxed);
    overlay::MEDIR.store(motor.config().medir_sesion, Ordering::Relaxed);
    if !demo {
        let multiplo = motor.config().multiplo_pico;
        let tx = tx.clone();
        std::thread::spawn(move || overlay::vigilar(multiplo, tx));
    }
    e.set_mensaje_error(!inicio.is_empty());
    e.set_mensaje(inicio.into());

    let enviar = |orden: fn() -> Orden| {
        let tx = tx.clone();
        move || {
            let _ = tx.send(orden());
        }
    };
    e.on_iniciar(enviar(|| Orden::VistaPrevia { abrir: false }));
    e.on_iniciar_y_abrir(enviar(|| Orden::VistaPrevia { abrir: true }));
    e.on_abrir_juego(enviar(|| Orden::AbrirJuego));
    e.on_reintentar(enviar(|| Orden::Reintentar));
    e.on_detener(enviar(|| Orden::Detener));
    e.on_revertir(enviar(|| Orden::Revertir));
    e.on_analizar(enviar(|| Orden::Diagnosticar));
    e.on_jugar_sin_optimizar(enviar(|| Orden::JugarSinOptimizar));
    e.on_minimizar(|| {
        bandeja::ocultar();
        animacion::parar();
    });
    // Cualquier uso de la ventana reanuda la animación si estaba detenida.
    e.on_despertar({
        let ui = app.as_weak();
        move || animacion::iniciar(ui.clone())
    });
    e.set_grano(ascii::grano());
    e.set_ascii_manos(ascii::manos(0, false).into());
    animacion::iniciar(app.as_weak());
    e.on_abrir_pruebas(enviar(|| Orden::AbrirPruebas));
    e.on_elegir_prueba({
        let tx = tx.clone();
        move |i| {
            let _ = tx.send(Orden::ElegirPrueba(i as usize));
        }
    });
    let _ = tx.send(Orden::CargarPruebas);
    e.on_guardar_nvidia({
        let tx = tx.clone();
        move |v| {
            let _ = tx.send(Orden::GuardarNvidia(v));
        }
    });
    e.on_guardar_medir_sesion({
        let tx = tx.clone();
        move |v| {
            let _ = tx.send(Orden::GuardarMedirSesion(v));
        }
    });
    e.on_guardar_overlay({
        let tx = tx.clone();
        move |v| {
            let _ = tx.send(Orden::GuardarOverlay(v));
        }
    });
    e.on_guardar_minimizar({
        let tx = tx.clone();
        move |v| {
            let _ = tx.send(Orden::GuardarMinimizar(v));
        }
    });
    e.on_cancelar({
        let (tx, ui) = (tx.clone(), app.as_weak());
        move || {
            if let Some(app) = ui.upgrade() {
                app.global::<Estado>().set_vp_visible(false);
            }
            let _ = tx.send(Orden::Cancelar);
        }
    });
    e.on_aplicar({
        let (tx, ui) = (tx.clone(), app.as_weak());
        move || {
            let Some(app) = ui.upgrade() else { return };
            let e = app.global::<Estado>();
            let todos = !e.get_vp_por_modulo();
            let modulos = e
                .get_vp_modulos()
                .iter()
                .filter(|m| todos || m.activo)
                .map(|m| m.nombre.to_string())
                .collect();
            let _ = tx.send(Orden::Aplicar(modulos));
        }
    });
    // Salir = restaurar y cerrar. La restauración es rápida y no depende de la ventana.
    e.on_salir(|| {
        session::restore_all();
        let _ = slint::quit_event_loop();
    });
    app.window().on_close_requested({
        let ui = app.as_weak();
        move || {
            if !SESION.load(Ordering::Relaxed) {
                return CloseRequestResponse::HideWindow;
            }
            if let Some(app) = ui.upgrade() {
                app.global::<Estado>().set_confirmar_salida(true);
            }
            CloseRequestResponse::KeepWindowShown
        }
    });

    // Menú de la bandeja: Abrir ventana y Detener.
    bandeja::instalar({
        let (tx, ui) = (tx.clone(), app.as_weak());
        move |accion| {
            bandeja::mostrar(true);
            animacion::iniciar(ui.clone());
            if let bandeja::Accion::Detener = accion {
                let _ = tx.send(Orden::Detener);
            }
        }
    });

    let trabajador = Trabajador {
        motor,
        ui: app.as_weak(),
        abrir_al_aplicar: false,
        pruebas: Vec::new(),
        elegidas: Vec::new(),
    };
    std::thread::spawn(move || trabajar(rx, trabajador));
    if !demo {
        let (tx, ui) = (tx.clone(), app.as_weak());
        std::thread::spawn(move || vigilar(tx, ui));
    }

    // Al abrir: diagnóstico automático y lista de optimizaciones (todas inactivas).
    let _ = tx.send(Orden::Diagnosticar);
    let _ = tx.send(Orden::Catalogo);

    // Escenas de ejemplo para revisar el diseño:
    // --demo [activa|jugando|vista|diagnostico|lista]
    let todos = || {
        vec![
            "Energía".to_string(),
            "Prioridad de CPU".into(),
            "Fortnite (.ini)".into(),
            "Procesos en segundo plano".into(),
            "NVIDIA".into(),
        ]
    };
    let vista = || Orden::VistaPrevia { abrir: false };
    match escena.as_deref() {
        Some("vista") => drop(tx.send(vista())),
        Some("activa" | "jugando" | "lista") => {
            e.set_lista_abierta(escena.as_deref() == Some("lista"));
            e.set_juego_abierto(escena.as_deref() == Some("jugando"));
            let _ = tx.send(vista());
            let _ = tx.send(Orden::Aplicar(todos()));
        }
        Some("diagnostico") => e.set_pagina(1),
        _ => {}
    }
    // Captura para revisar el diseño. Con el sistema real espera a que termine el diagnóstico.
    if let Some(ruta) = valor("--captura") {
        if let Some(Ok(pagina)) = valor("--pagina").map(|p| p.parse()) {
            e.set_pagina(pagina);
        }
        let ui = app.as_weak();
        let espera = Duration::from_millis(if demo { 2500 } else { 15000 });
        slint::Timer::single_shot(espera, move || {
            if let Some(app) = ui.upgrade() {
                capturar(&app, &ruta);
            }
            let _ = slint::quit_event_loop();
        });
    }

    // Para revisar el diseño en otras resoluciones: --tam 1366x768
    let tam = valor("--tam").and_then(|t| {
        let (w, h) = t.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
    });
    if let Some((w, h)) = tam {
        app.window().set_size(slint::LogicalSize::new(w, h));
    }
    if app.show().is_ok() {
        let _ = slint::run_event_loop();
    }
    session::restore_all();
    bandeja::icono(false);
}
