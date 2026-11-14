//! Motor de la interfaz: los comandos que la ventana le pide al núcleo. La interfaz solo
//! conoce este trait, así que corre igual contra el sistema real o contra el simulado.
use brouken_core::fortnite_ini::{self, ModoRendimiento};
use brouken_core::hardware::{self, Ficha};
use brouken_core::historial;
use brouken_core::profiles::{self, Config};
use brouken_core::report::{self, FilaCambio};
use brouken_core::session::{self, Ajuste, Cambio, Estado, Informe, Sesion};
use brouken_core::sistema::SistemaReal;
use brouken_core::{
    admin, backup, diagnostics, launcher, license, logger, power, priority, processes, watchdog,
    VERSION,
};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Fila {
    pub modulo: String,
    pub ajuste: String,
    pub antes: String,
    pub despues: String,
    /// "sólida", "débil" o "placebo"
    pub evidencia: String,
}

pub struct Diagnostico {
    pub ficha: Vec<(String, String)>,
    pub perfil: String,
    /// (es advertencia, texto)
    pub avisos: Vec<(bool, String)>,
}

pub struct VistaPrevia {
    pub perfil: String,
    /// Solo los ajustes que van a cambiar.
    pub filas: Vec<Fila>,
    pub alertas: Vec<String>,
    /// Motivo por el que todavía no se puede aplicar.
    pub bloqueo: Option<String>,
    /// Hardware y perfil validados: alcanza con una única confirmación.
    pub automatico: bool,
    pub modulos: Vec<String>,
}

pub struct Inicio {
    /// Todas las optimizaciones, con el resultado de aplicarlas.
    pub optimizaciones: Vec<Optimizacion>,
    pub avisos: Vec<String>,
    pub vigia: bool,
}

/// Cuándo se nota una optimización.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Efecto {
    /// En cuanto se aplica (plan de energía, prioridad de otros programas, solo lectura).
    Inmediato,
    /// Cuando se abre el juego: el `.ini`, la prioridad IFEO y el perfil de NVIDIA se leen
    /// al arrancar Fortnite.
    AlAbrirJuego,
}

/// En qué punto está una optimización.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fase {
    /// Todavía no hay sesión: se aplicaría al iniciarla.
    Inactiva,
    /// Aplicada y verificada leyendo el valor de vuelta.
    Aplicada,
    /// El sistema ya tenía ese valor: no hizo falta tocarlo.
    YaEstaba,
    /// No se pudo o no corresponde aplicarla, con el motivo.
    NoAplicada(String),
}

/// Una fila de la lista de optimizaciones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Optimizacion {
    pub nombre: String,
    /// Valor de antes y de después, en palabras.
    pub detalle: String,
    /// "sólida", "débil" o "placebo"
    pub evidencia: String,
    pub efecto: Efecto,
    pub fase: Fase,
}

fn efecto_de(a: &Ajuste) -> Efecto {
    match a {
        Ajuste::PlanEnergia | Ajuste::Proceso { .. } | Ajuste::IniSoloLectura { .. } => {
            Efecto::Inmediato
        }
        Ajuste::Ifeo | Ajuste::Ini { .. } | Ajuste::Nvidia | Ajuste::GpuApp { .. } => {
            Efecto::AlAbrirJuego
        }
    }
}

fn fase_de(e: &Option<Result<Estado, brouken_core::error::AppError>>) -> Fase {
    match e {
        Some(Ok(Estado::Aplicado)) => Fase::Aplicada,
        Some(Ok(Estado::SinCambio)) => Fase::YaEstaba,
        Some(Ok(Estado::Saltado(m) | Estado::Revertido(m))) => Fase::NoAplicada(m.clone()),
        Some(Err(e)) => Fase::NoAplicada(e.to_string()),
        None => Fase::NoAplicada("no hay una sesión activa".into()),
    }
}

/// Arma la lista de optimizaciones a partir del plan. `antes` es el valor actual de cada
/// cambio y `fases` el resultado de aplicarlo (`None` si todavía no hay sesión). Los
/// ajustes que se omitieron al armar el plan quedan al final como "no aplicada".
pub fn construir(
    plan: &[Cambio],
    antes: &[Option<String>],
    fases: Option<&[Fase]>,
    omitidos: &[String],
) -> Vec<Optimizacion> {
    let mut v = Vec::new();
    let mut procesos: Vec<(&Cambio, Fase)> = Vec::new();
    for (i, c) in plan.iter().enumerate() {
        let previo = antes.get(i).and_then(|a| a.as_deref());
        let ya = previo.is_some_and(|a| a.eq_ignore_ascii_case(&c.valor));
        let fase = match fases.and_then(|f| f.get(i)) {
            Some(f) => f.clone(),
            None if ya => Fase::YaEstaba,
            None => Fase::Inactiva,
        };
        if matches!(c.ajuste, Ajuste::Proceso { .. }) {
            procesos.push((c, fase));
            continue;
        }
        let despues = legible(c, Some(&c.valor));
        v.push(Optimizacion {
            nombre: c.etiqueta.clone(),
            detalle: if ya {
                despues
            } else {
                format!("{} → {despues}", legible(c, previo))
            },
            evidencia: c.evidencia.texto().to_string(),
            efecto: efecto_de(&c.ajuste),
            fase,
        });
    }
    // Todos los programas en segundo plano van en una sola fila.
    if let Some((primero, _)) = procesos.first() {
        let mut nombres: Vec<&str> = procesos
            .iter()
            .filter_map(|(c, _)| match &c.ajuste {
                Ajuste::Proceso { nombre, .. } => Some(nombre.as_str()),
                _ => None,
            })
            .collect();
        nombres.sort_by_key(|n| n.to_lowercase());
        nombres.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let lista = if nombres.len() > 4 {
            format!("{}… y {} más", nombres[..4].join(", "), nombres.len() - 4)
        } else {
            nombres.join(", ")
        };
        let aplicados = procesos
            .iter()
            .filter(|(_, f)| matches!(f, Fase::Aplicada | Fase::YaEstaba))
            .count();
        let fase = if procesos.iter().all(|(_, f)| *f == Fase::Inactiva) {
            Fase::Inactiva
        } else if aplicados > 0 {
            Fase::Aplicada
        } else {
            let motivo = procesos.iter().find_map(|(_, f)| match f {
                Fase::NoAplicada(m) => Some(m.clone()),
                _ => None,
            });
            Fase::NoAplicada(motivo.unwrap_or_else(|| "ninguno se pudo cambiar".into()))
        };
        let cuenta = if fases.is_some() && aplicados != procesos.len() {
            format!("{aplicados} de {} procesos", procesos.len())
        } else {
            format!("{} procesos", procesos.len())
        };
        v.push(Optimizacion {
            nombre: "Bajar la prioridad de programas en segundo plano".into(),
            detalle: format!("{cuenta}: {lista}"),
            evidencia: primero.evidencia.texto().to_string(),
            efecto: Efecto::Inmediato,
            fase,
        });
    }
    // Lo que se omitió al armar el plan ("ajuste: motivo").
    for o in omitidos {
        let (nombre, motivo) = o.split_once(": ").unwrap_or((o.as_str(), "no corresponde"));
        v.push(Optimizacion {
            nombre: nombre.to_string(),
            detalle: String::new(),
            evidencia: "débil".into(),
            efecto: Efecto::AlAbrirJuego,
            fase: Fase::NoAplicada(motivo.trim_end_matches('.').to_string()),
        });
    }
    v
}

#[derive(Default)]
pub struct Fin {
    pub restaurados: usize,
    pub conservados: Vec<String>,
    pub pendientes: Vec<String>,
}

pub trait Motor: Send {
    fn diagnosticar(&mut self) -> Result<Diagnostico, String>;
    /// Todas las optimizaciones del perfil, sin aplicar nada (para mostrarlas como inactivas).
    fn catalogo(&mut self) -> Result<Vec<Optimizacion>, String>;
    fn vista_previa(&mut self) -> Result<VistaPrevia, String>;
    fn aplicar(&mut self, modulos: &[String]) -> Result<Inicio, String>;
    /// Le pide al launcher de Epic que abra Fortnite.
    fn abrir_juego(&mut self) -> Result<(), String>;
    fn detener(&mut self) -> Fin;
    /// Restaura la sesión activa y cualquier journal que haya quedado de antes.
    fn revertir(&mut self) -> Result<Fin, String>;
    /// El juego arrancó: la clave de prioridad ya cumplió su función.
    fn juego_arranco(&mut self);
    fn config(&mut self) -> &mut Config;
    fn guardar_config(&mut self);
    /// `true` si los datos son de ejemplo.
    fn demo(&self) -> bool {
        false
    }
}

/// Valor de un ajuste en palabras, para mostrar en pantalla.
pub fn legible(c: &Cambio, valor: Option<&str>) -> String {
    let Some(v) = valor else {
        return "Sin definir".into();
    };
    match &c.ajuste {
        Ajuste::PlanEnergia => power::nombre_largo(v),
        Ajuste::Ifeo => v
            .parse()
            .map(|n| priority::texto(n).to_string())
            .unwrap_or_else(|_| v.to_string()),
        Ajuste::Proceso { .. } => v
            .parse()
            .map(|c| processes::nombre_clase(c).to_string())
            .unwrap_or_else(|_| v.to_string()),
        Ajuste::IniSoloLectura { .. } | Ajuste::Nvidia => {
            if v == "1" { "Activado" } else { "Desactivado" }.into()
        }
        Ajuste::GpuApp { .. } => if v.contains("GpuPreference=2") {
            "Alto rendimiento"
        } else {
            v
        }
        .into(),
        Ajuste::Ini { .. } => match v {
            "True" => "Activado".into(),
            "False" => "Desactivado".into(),
            _ => v.trim_end_matches(".000000").to_string(),
        },
    }
}

fn fila(c: &Cambio, antes: Option<&str>) -> Fila {
    Fila {
        modulo: c.modulo.texto().to_string(),
        ajuste: c.etiqueta.clone(),
        antes: legible(c, antes),
        despues: legible(c, Some(&c.valor)),
        evidencia: c.evidencia.texto().to_string(),
    }
}

fn real() -> Box<dyn session::Backend> {
    Box::new(SistemaReal)
}

fn juego_o_launcher() -> bool {
    processes::juego_abierto().unwrap_or(true) || processes::launcher_abierto().unwrap_or(true)
}

struct Preparado {
    perfil: profiles::Perfil,
    plan: Vec<Cambio>,
    omitidos: Vec<String>,
    ruta_ini: PathBuf,
}

/// Resultado de armar el plan.
struct Armado {
    ficha: Ficha,
    ruta_ini: PathBuf,
    modo: ModoRendimiento,
    perfil: profiles::Perfil,
    plan: Vec<Cambio>,
    omitidos: Vec<String>,
}

/// Motor contra el sistema real.
pub struct MotorReal {
    cfg: Config,
    ficha: Option<Ficha>,
    preparado: Option<Preparado>,
    vigia_lanzado: bool,
    // Para el informe y el registro de sesiones.
    cambios: Vec<FilaCambio>,
    notas: Vec<String>,
}

impl MotorReal {
    pub fn nuevo() -> MotorReal {
        MotorReal {
            cfg: Config::cargar(),
            ficha: None,
            preparado: None,
            vigia_lanzado: false,
            cambios: Vec::new(),
            notas: Vec::new(),
        }
    }

    /// Arma el plan completo, sin tocar nada. En modo completo suma todos los programas
    /// pesados que detecta, para bajarles la prioridad.
    fn armar(&mut self) -> Result<Armado, String> {
        let ruta_ini = Self::ruta_ini()?;
        let ficha = self.ficha(false).clone();
        let ini = fortnite_ini::cargar(&ruta_ini).map_err(|e| e.to_string())?;
        let mut descartados = Vec::new();
        let perfiles = profiles::disponibles(&mut descartados).map_err(|e| e.to_string())?;
        let mut perfil = profiles::elegir(&perfiles, &ficha, self.cfg.perfil.as_deref())
            .ok_or("No hay ningún perfil disponible.")?
            .clone();
        let claves = fortnite_ini::claves_conocidas().map_err(|e| e.to_string())?;
        let mut cfg = self.cfg.clone();
        // Resolución 3D, Reflex y límite de FPS salen de la PC y de las sesiones medidas.
        let pruebas = historial::listar(cfg.multiplo_pico).unwrap_or_default();
        profiles::completar(&mut perfil, &mut cfg, &ficha, &pruebas);
        if cfg.completo {
            let pesados = processes::pesados(Duration::from_secs(2)).unwrap_or_default();
            // Se baja a quien conviene según su tipo. Las llamadas y capturas que están
            // abiertas también se pasan al plan, que las deja sin tocar y lo avisa en la
            // lista ("protegido: es de llamadas").
            let mut nombres = processes::elegir_para_bajar(&pesados);
            nombres.extend(
                pesados
                    .iter()
                    .filter(|p| processes::politica(&p.nombre).0.is_none())
                    .map(|p| p.nombre.clone()),
            );
            // Este programa y su vigía no se bajan la prioridad a sí mismos.
            nombres.retain(|n| !n.to_lowercase().starts_with("broukenfps"));
            nombres.sort_by_key(|n| n.to_lowercase());
            nombres.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            cfg.procesos = nombres;
        }
        let mut omitidos = Vec::new();
        let plan = profiles::armar_plan(
            &perfil,
            &cfg,
            license::plan_actual(),
            &ruta_ini,
            &ini,
            &claves,
            &mut omitidos,
        );
        Ok(Armado {
            ficha,
            ruta_ini,
            modo: ini.modo_rendimiento(),
            perfil,
            plan,
            omitidos,
        })
    }

    /// La ficha se detecta una vez (tarda unos segundos) y se reutiliza.
    fn ficha(&mut self, renovar: bool) -> &Ficha {
        if renovar {
            self.ficha = None;
        }
        self.ficha.get_or_insert_with(|| {
            // Sin manifiesto del launcher el disco queda "no determinado": no se adivina.
            let carpeta = hardware::carpeta_fortnite().ok().flatten();
            Ficha::detectar(carpeta.as_deref())
        })
    }

    fn ruta_ini() -> Result<PathBuf, String> {
        let mut inis = admin::inis_candidatos().map_err(|e| e.to_string())?;
        match inis.len() {
            0 => Err("No se encontró la configuración de Fortnite. Abrí el juego una vez para que la cree.".into()),
            1 => Ok(inis.remove(0)),
            _ => Err("El programa se elevó con una cuenta distinta a la tuya y hay varios usuarios con Fortnite. Por ahora elegí el tuyo desde la consola (broukenfps-cli.exe).".into()),
        }
    }

    fn datos_informe(&self) -> report::Datos<'static> {
        let (perfil, etiqueta) = match &self.preparado {
            Some(p) => (p.perfil.nombre.clone(), p.perfil.etiqueta()),
            None => (String::new(), "NO VALIDADO"),
        };
        report::Datos {
            version: VERSION,
            fecha: logger::ahora(),
            hardware: self.ficha.as_ref().map(Ficha::pares).unwrap_or_default(),
            perfil,
            etiqueta_perfil: etiqueta,
            cambios: self.cambios.clone(),
            comparacion: None,
            notas: self.notas.clone(),
        }
    }

    fn fin(&mut self, inf: Informe) -> Fin {
        self.notas = inf
            .conservados
            .iter()
            .map(|c| {
                format!("{c}: cambiado por el usuario durante la sesión; se conservó su valor.")
            })
            .collect();
        report::registrar_sesion(&self.datos_informe(), &inf);
        Fin {
            restaurados: inf.restaurados.len(),
            conservados: inf.conservados,
            pendientes: inf.pendientes,
        }
    }
}

impl Motor for MotorReal {
    fn diagnosticar(&mut self) -> Result<Diagnostico, String> {
        let ficha = self.ficha(true).clone();
        let modo = admin::inis_candidatos()
            .ok()
            .and_then(|v| v.into_iter().next())
            .and_then(|p| fortnite_ini::cargar(&p).ok())
            .map(|i| i.modo_rendimiento());
        let pesados = processes::pesados(Duration::from_secs(2)).unwrap_or_default();
        let estado = diagnostics::Estado {
            modo_rendimiento: modo,
            juego_abierto: processes::juego_abierto().unwrap_or(false),
            usuario_elevado_distinto: admin::usuario_elevado_distinto(),
            pesados: &pesados,
            ram_libre_mb: hardware::memoria().1,
            hags: diagnostics::hags_activo(),
        };
        let mut descartados = Vec::new();
        let perfiles = profiles::disponibles(&mut descartados).map_err(|e| e.to_string())?;
        let perfil = profiles::elegir(&perfiles, &ficha, self.cfg.perfil.as_deref())
            .map(|p| format!("{} · {}", p.nombre, etiqueta_legible(p.etiqueta())))
            .unwrap_or_default();
        let mut avisos: Vec<(bool, String)> = diagnostics::analizar(&ficha, &estado)
            .into_iter()
            .map(|a| (a.nivel == diagnostics::Nivel::Advertencia, a.texto))
            .collect();
        avisos.extend(descartados.into_iter().map(|d| (true, d)));
        Ok(Diagnostico {
            ficha: ficha
                .pares()
                .into_iter()
                .map(|(k, v)| (k, abreviar(&v)))
                .collect(),
            perfil,
            avisos,
        })
    }

    fn catalogo(&mut self) -> Result<Vec<Optimizacion>, String> {
        let a = self.armar()?;
        let antes: Vec<Option<String>> = Sesion::nueva(real(), PathBuf::new())
            .previsualizar(&a.plan)
            .into_iter()
            .map(|f| f.actual)
            .collect();
        Ok(construir(&a.plan, &antes, None, &a.omitidos))
    }

    fn abrir_juego(&mut self) -> Result<(), String> {
        launcher::abrir_fortnite().map_err(|e| e.to_string())
    }

    fn vista_previa(&mut self) -> Result<VistaPrevia, String> {
        let Armado {
            ficha,
            ruta_ini,
            modo,
            perfil,
            plan,
            omitidos,
        } = self.armar()?;
        let mut alertas = Vec::new();
        let mut bloqueo = None;
        match modo {
            ModoRendimiento::Activo => {}
            ModoRendimiento::Inactivo => {
                bloqueo = Some("Fortnite no está en Modo Rendimiento, y este programa no lo cambia por vos. En el juego: Configuración > Video > Modo de renderizado > Rendimiento. Reiniciá el juego, cerralo y volvé a comprobar.".to_string())
            }
            ModoRendimiento::Desconocido => alertas.push(
                "no se pudo determinar el modo de renderizado (la clave no está en tu archivo).".into(),
            ),
        }
        if bloqueo.is_none() && juego_o_launcher() {
            bloqueo = Some("Fortnite o el launcher de Epic están abiertos. La configuración del juego solo se edita con ambos cerrados: cerralos y volvé a comprobar.".into());
        }

        // Un programa de llamadas que se deja sin tocar es lo esperado: no obliga a confirmar
        // módulo por módulo. Sí lo hace una clave que falta en el `.ini`.
        let es_programa = |o: &String| {
            o.split(": ")
                .next()
                .is_some_and(|n| n.to_lowercase().ends_with(".exe"))
        };
        let automatico = perfil.validado
            && ficha.gpu_generacion.is_some()
            && !omitidos.iter().any(|o| !es_programa(o));
        alertas.extend(omitidos.iter().map(|o| match o.split_once(": ") {
            Some((nombre, motivo)) => format!("{nombre}: {}.", motivo.trim_end_matches('.')),
            None => format!("{o}."),
        }));
        if let Some(c) = plan.iter().find(|c| c.ajuste == Ajuste::Ifeo) {
            alertas.push("Epic no tiene una postura oficial sobre cómo se cambia la prioridad de CPU. Podés desactivarlo en Configuración.".into());
            if c.valor == priority::ALTA.to_string() {
                alertas.push("la prioridad Alta con 2 núcleos puede quitarle CPU a otros procesos, incluido el anticheat.".into());
            }
        }
        if plan.iter().any(|c| c.ajuste == Ajuste::Nvidia) {
            alertas.push("el perfil de NVIDIA usa identificadores que no están verificados contra tu driver.".into());
        }
        if plan
            .iter()
            .any(|c| matches!(c.ajuste, Ajuste::IniSoloLectura { .. }))
        {
            alertas.push("con el archivo en solo lectura Fortnite no puede cambiar de modo ni guardar ajustes del menú durante la sesión.".into());
        }

        // Se muestran solo los ajustes que van a cambiar. Los programas en segundo plano
        // van en una sola fila: pueden ser decenas de procesos.
        let previas = Sesion::nueva(real(), PathBuf::new()).previsualizar(&plan);
        let cambia = |(f, c): &(&session::Fila, &Cambio)| {
            !f.actual
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&c.valor))
        };
        let pares: Vec<(&session::Fila, &Cambio)> = previas.iter().zip(&plan).collect();
        let (procesos, otros): (Vec<_>, Vec<_>) = pares
            .into_iter()
            .partition(|(_, c)| matches!(c.ajuste, Ajuste::Proceso { .. }));
        let mut filas: Vec<Fila> = otros
            .iter()
            .filter(|p| cambia(p))
            .map(|(f, c)| fila(c, f.actual.as_deref()))
            .collect();
        let mut programas: Vec<&str> = procesos
            .iter()
            .filter_map(|(_, c)| match &c.ajuste {
                Ajuste::Proceso { nombre, .. } => Some(nombre.as_str()),
                _ => None,
            })
            .collect();
        programas.sort_by_key(|n| n.to_lowercase());
        programas.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if let Some((_, primero)) = procesos.first() {
            filas.push(Fila {
                modulo: primero.modulo.texto().to_string(),
                ajuste: format!("Bajar la prioridad de {} programas", programas.len()),
                antes: "Normal".into(),
                despues: "Según su tipo".into(),
                evidencia: primero.evidencia.texto().to_string(),
            });
        }
        let mut modulos: Vec<String> = Vec::new();
        for f in &filas {
            if !modulos.contains(&f.modulo) {
                modulos.push(f.modulo.clone());
            }
        }
        let vista = VistaPrevia {
            perfil: format!(
                "{} · {}",
                perfil.nombre,
                etiqueta_legible(perfil.etiqueta())
            ),
            filas,
            alertas,
            bloqueo,
            automatico,
            modulos,
        };
        self.preparado = Some(Preparado {
            perfil,
            plan,
            omitidos,
            ruta_ini,
        });
        Ok(vista)
    }

    fn aplicar(&mut self, modulos: &[String]) -> Result<Inicio, String> {
        let Some(p) = &self.preparado else {
            return Err("Primero hay que abrir la vista previa.".into());
        };
        if juego_o_launcher() {
            return Err(
                "Fortnite o el launcher de Epic están abiertos. Cerralos para empezar.".into(),
            );
        }
        let plan: Vec<Cambio> = p
            .plan
            .iter()
            .filter(|c| modulos.iter().any(|m| m == c.modulo.texto()))
            .cloned()
            .collect();
        let journal = watchdog::ruta_journal().map_err(|e| e.to_string())?;
        let mut avisos = Vec::new();
        if let Err(e) = backup::punto_restauracion() {
            avisos.push(format!(
                "{e}. El journal y la copia de la configuración siguen protegiendo los cambios."
            ));
        }
        backup::copiar_ini(&p.ruta_ini).map_err(|e| {
            format!("No se pudo hacer la copia de la configuración: {e}. No se aplicó nada.")
        })?;

        session::activar(Sesion::nueva(real(), journal));
        if !self.vigia_lanzado {
            match watchdog::lanzar() {
                Ok(()) => self.vigia_lanzado = true,
                Err(e) => avisos.push(format!("No se pudo lanzar el proceso vigía: {e}.")),
            }
        }
        let previas = Sesion::nueva(real(), PathBuf::new()).previsualizar(&plan);
        let mut fases = Vec::new();
        self.cambios.clear();
        for (c, previa) in plan.iter().zip(&previas) {
            let antes = previa.actual.as_deref();
            let estado = session::con_sesion(|s| s.aplicar(c));
            fases.push(fase_de(&estado));
            let texto = match &estado {
                Some(Ok(Estado::Aplicado)) => "aplicado y verificado".to_string(),
                Some(Ok(Estado::SinCambio)) => "ya tenía ese valor".to_string(),
                Some(Ok(Estado::Saltado(m))) => format!("saltado: {m}"),
                Some(Ok(Estado::Revertido(m))) => format!("revertido: {m}"),
                Some(Err(e)) => format!("error de journal: {e}"),
                None => "saltado: sin sesión".to_string(),
            };
            if !matches!(estado, Some(Ok(Estado::Aplicado | Estado::SinCambio))) {
                avisos.push(format!("{}: {texto}", c.etiqueta));
            }
            logger::log("OK", &format!("{}: {texto}", c.etiqueta));
            self.cambios.push(report::fila(c, antes, &texto));
        }
        let antes: Vec<Option<String>> = previas.into_iter().map(|f| f.actual).collect();
        let omitidos = self
            .preparado
            .as_ref()
            .map(|p| p.omitidos.clone())
            .unwrap_or_default();
        Ok(Inicio {
            optimizaciones: construir(&plan, &antes, Some(&fases), &omitidos),
            avisos,
            vigia: self.vigia_lanzado,
        })
    }

    fn detener(&mut self) -> Fin {
        match session::restore_all() {
            Some(inf) => self.fin(inf),
            None => Fin::default(),
        }
    }

    fn revertir(&mut self) -> Result<Fin, String> {
        let mut fin = self.detener();
        if fin.pendientes.is_empty() {
            // Journal de una ejecución anterior que no llegó a restaurarse.
            if watchdog::recuperar(real, false).map_err(|e| e.to_string())? {
                fin.restaurados += 1;
            }
        }
        Ok(fin)
    }

    fn juego_arranco(&mut self) {
        session::con_sesion(|s| s.restaurar_si(|a| *a == Ajuste::Ifeo));
        logger::log(
            "OK",
            "Fortnite arrancó: se quitó la clave de prioridad IFEO",
        );
    }

    fn config(&mut self) -> &mut Config {
        &mut self.cfg
    }

    fn guardar_config(&mut self) {
        if let Err(e) = self.cfg.guardar() {
            logger::log("ERROR", &e.to_string());
        }
    }
}

pub fn etiqueta_legible(etiqueta: &str) -> &'static str {
    if etiqueta == "VALIDADO" {
        "Validado"
    } else {
        "No validado"
    }
}

/// Acorta los textos de la ficha para que entren en una línea de la pantalla
/// ("Intel(R) Core(TM) i3-7100 CPU @ 3.90GHz (2 núcleos...)" -> "Intel Core i3-7100 (2 núcleos...)").
fn abreviar(valor: &str) -> String {
    let mut v = valor
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("NVIDIA ", "");
    if let (Some(desde), Some(hasta)) = (v.find(" CPU @"), v.find(" (")) {
        if desde < hasta {
            v.replace_range(desde..hasta, "");
        }
    }
    v.replace(" (canales no determinados)", "")
        .replace(", generación ", ", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abrevia_la_ficha_sin_perder_datos() {
        assert_eq!(
            abreviar("Intel(R) Core(TM) i3-7100 CPU @ 3.90GHz (2 núcleos, 4 hilos)"),
            "Intel Core i3-7100 (2 núcleos, 4 hilos)"
        );
        assert_eq!(
            abreviar("NVIDIA GeForce GTX 1050 (2048 MB, generación pascal)"),
            "GeForce GTX 1050 (2048 MB, pascal)"
        );
        assert_eq!(
            abreviar("16336 MB, 2 módulos (canales no determinados)"),
            "16336 MB, 2 módulos"
        );
        assert_eq!(
            abreviar("8192 MB, 1 módulo (un solo canal)"),
            "8192 MB, 1 módulo (un solo canal)"
        );
        assert_eq!(abreviar("ssd"), "ssd");
    }

    use brouken_core::session::{Evidencia, Modulo};

    fn cambio(modulo: Modulo, etiqueta: &str, ajuste: Ajuste, valor: &str) -> Cambio {
        Cambio {
            modulo,
            etiqueta: etiqueta.into(),
            ajuste,
            valor: valor.into(),
            evidencia: Evidencia::Solida,
        }
    }

    fn ini(clave: &str) -> Ajuste {
        Ajuste::Ini {
            ruta: "x.ini".into(),
            seccion: "S".into(),
            clave: clave.into(),
        }
    }

    fn proceso(pid: u32, nombre: &str) -> Cambio {
        cambio(
            Modulo::Procesos,
            "proceso",
            Ajuste::Proceso {
                pid,
                nombre: nombre.into(),
            },
            "16384",
        )
    }

    fn plan() -> Vec<Cambio> {
        vec![
            cambio(
                Modulo::Energia,
                "Plan de energía",
                Ajuste::PlanEnergia,
                "p2",
            ),
            cambio(Modulo::Prioridad, "Prioridad", Ajuste::Ifeo, "6"),
            cambio(Modulo::Fortnite, "Sombras", ini("sombras"), "0"),
            cambio(Modulo::Fortnite, "V-Sync", ini("vsync"), "False"),
            proceso(1, "chrome.exe"),
            proceso(2, "Chrome.exe"),
            proceso(3, "discord.exe"),
        ]
    }

    fn antes() -> Vec<Option<String>> {
        ["p1", "Sin definir", "3", "False", "32", "32", "32"]
            .map(|s| Some(s.to_string()))
            .to_vec()
    }

    #[test]
    fn antes_de_la_sesion_todo_figura_inactivo_salvo_lo_que_ya_estaba() {
        let l = construir(&plan(), &antes(), None, &[]);
        // Los 3 procesos van en una sola fila.
        assert_eq!(l.len(), 5);
        let fase = |nombre: &str| {
            l.iter()
                .find(|o| o.nombre.starts_with(nombre))
                .unwrap()
                .fase
                .clone()
        };
        assert_eq!(fase("Plan de energía"), Fase::Inactiva);
        assert_eq!(fase("Sombras"), Fase::Inactiva);
        // El V-Sync ya estaba apagado: no hace falta tocarlo.
        assert_eq!(fase("V-Sync"), Fase::YaEstaba);
        assert_eq!(fase("Bajar la prioridad"), Fase::Inactiva);
    }

    #[test]
    fn despues_de_aplicar_cada_una_muestra_su_resultado_y_cuando_se_nota() {
        let fases = [
            Fase::Aplicada,
            Fase::Aplicada,
            Fase::Aplicada,
            Fase::YaEstaba,
            Fase::Aplicada,
            Fase::NoAplicada("protegido".into()),
            Fase::Aplicada,
        ];
        let l = construir(&plan(), &antes(), Some(&fases), &[]);
        let por = |n: &str| l.iter().find(|o| o.nombre.starts_with(n)).unwrap();
        // Plan de energía y programas: inmediato. Prioridad IFEO y .ini: al abrir el juego.
        assert_eq!(por("Plan de energía").efecto, Efecto::Inmediato);
        assert_eq!(por("Prioridad").efecto, Efecto::AlAbrirJuego);
        assert_eq!(por("Sombras").efecto, Efecto::AlAbrirJuego);
        assert_eq!(por("Sombras").detalle, "3 → 0");
        // Si un programa se pudo y otro no, la fila cuenta cuántos.
        let p = por("Bajar la prioridad");
        assert_eq!(p.fase, Fase::Aplicada);
        assert_eq!(p.detalle, "2 de 3 procesos: chrome.exe, discord.exe");
    }

    #[test]
    fn si_ningun_programa_se_pudo_cambiar_la_fila_lo_dice() {
        let plan = vec![proceso(1, "a.exe"), proceso(2, "b.exe")];
        let fases = [
            Fase::NoAplicada("protegido".into()),
            Fase::NoAplicada("terminó".into()),
        ];
        let l = construir(&plan, &[None, None], Some(&fases), &[]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].fase, Fase::NoAplicada("protegido".into()));
    }

    #[test]
    fn lo_omitido_al_armar_el_plan_queda_como_no_aplicado_con_su_motivo() {
        let omitidos = vec![
            "Distancia de visión: la clave sg.ViewDistanceQuality no está en tu archivo"
                .to_string(),
            "Perfil de NVIDIA: no incluido en tu plan.".to_string(),
        ];
        let l = construir(&[], &[], None, &omitidos);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].nombre, "Distancia de visión");
        assert_eq!(
            l[0].fase,
            Fase::NoAplicada("la clave sg.ViewDistanceQuality no está en tu archivo".into())
        );
        assert_eq!(l[1].fase, Fase::NoAplicada("no incluido en tu plan".into()));
    }

    #[test]
    fn la_prioridad_de_un_programa_se_muestra_en_palabras() {
        let c = proceso(1, "onedrive.exe");
        assert_eq!(legible(&c, Some("64")), "Mínima");
        assert_eq!(legible(&c, Some("16384")), "Bajo lo normal");
        assert_eq!(legible(&c, Some("32")), "Normal");
    }

    #[test]
    fn el_plan_de_energia_muestra_el_nombre_y_no_el_guid() {
        let c = cambio(
            Modulo::Energia,
            "Plan",
            Ajuste::PlanEnergia,
            "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
        );
        assert_eq!(legible(&c, Some(&c.valor)), "Alto rendimiento");
        assert_eq!(
            legible(&c, Some("381b4222-f694-41f0-9685-ff5bb260df2e")),
            "Equilibrado"
        );
    }
}
