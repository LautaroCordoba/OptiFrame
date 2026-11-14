//! Ciclo de vida de la sesión: journal en disco, aplicar con verificación y
//! restauración en tres vías. Todo ajuste (ini, registro, energía, prioridades) pasa
//! por el mismo camino, así que hay una sola lógica de seguridad que probar.
//!
//! Journal (./backup_optimizacion/session.txt), una línea por ajuste, campos separados
//! por tabulador: `a  tipo  p1  p2  p3  etiqueta  habia_original  original  aplicado`.
//! Las notas (por ejemplo el orden de la prueba a ciegas) son `n  clave  valor`.
use crate::error::{AppError, Res};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};
use std::time::Duration;

const CABECERA: &str = "#broukenfps-journal 1";

/// Un ajuste reversible del sistema. Los datos alcanzan para restaurarlo desde el journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ajuste {
    /// GUID del plan de energía activo.
    PlanEnergia,
    /// Valor CpuPriorityClass de la clave IFEO del juego.
    Ifeo,
    /// Clase de prioridad de un proceso de terceros.
    Proceso { pid: u32, nombre: String },
    /// Una clave del GameUserSettings.ini.
    Ini {
        ruta: String,
        seccion: String,
        clave: String,
    },
    /// Atributo de solo lectura del .ini ("0" / "1").
    IniSoloLectura { ruta: String },
    /// Perfil de NVIDIA importado con Profile Inspector.
    Nvidia,
    /// Preferencia de GPU de Windows para el ejecutable del juego (`GpuPreference=2;` = alto
    /// rendimiento).
    GpuApp { exe: String },
}

impl Ajuste {
    /// Las claves del .ini nunca se agregan a ciegas: si no existen, se saltan.
    fn se_puede_crear(&self) -> bool {
        !matches!(self, Ajuste::Ini { .. })
    }

    fn campos(&self) -> [String; 4] {
        let v = String::new;
        match self {
            Ajuste::PlanEnergia => ["plan".into(), v(), v(), v()],
            Ajuste::Ifeo => ["ifeo".into(), v(), v(), v()],
            Ajuste::Proceso { pid, nombre } => {
                ["proc".into(), pid.to_string(), nombre.clone(), v()]
            }
            Ajuste::Ini {
                ruta,
                seccion,
                clave,
            } => ["ini".into(), ruta.clone(), seccion.clone(), clave.clone()],
            Ajuste::IniSoloLectura { ruta } => ["ro".into(), ruta.clone(), v(), v()],
            Ajuste::Nvidia => ["nvidia".into(), v(), v(), v()],
            Ajuste::GpuApp { exe } => ["gpuapp".into(), exe.clone(), v(), v()],
        }
    }

    fn desde_campos(c: &[String]) -> Res<Ajuste> {
        let malo = || AppError::Formato("ajuste desconocido en el journal".into());
        Ok(match c.first().map(String::as_str) {
            Some("plan") => Ajuste::PlanEnergia,
            Some("ifeo") => Ajuste::Ifeo,
            Some("proc") => Ajuste::Proceso {
                pid: c[1].parse().map_err(|_| malo())?,
                nombre: c[2].clone(),
            },
            Some("ini") => Ajuste::Ini {
                ruta: c[1].clone(),
                seccion: c[2].clone(),
                clave: c[3].clone(),
            },
            Some("ro") => Ajuste::IniSoloLectura { ruta: c[1].clone() },
            Some("nvidia") => Ajuste::Nvidia,
            Some("gpuapp") => Ajuste::GpuApp { exe: c[1].clone() },
            _ => return Err(malo()),
        })
    }
}

/// Acceso al sistema real o simulado. `None` significa "no existe".
pub trait Backend: Send {
    fn leer(&self, a: &Ajuste) -> Res<Option<String>>;
    /// `None` borra el ajuste (vuelve a "no existe").
    fn escribir(&self, a: &Ajuste, valor: Option<&str>) -> Res<()>;
}

/// Calidad del respaldo de cada tweak. Siempre se muestra con texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidencia {
    Solida,
    Debil,
    Placebo,
}

impl Evidencia {
    pub fn texto(self) -> &'static str {
        match self {
            Evidencia::Solida => "sólida",
            Evidencia::Debil => "débil",
            Evidencia::Placebo => "placebo",
        }
    }
    pub fn desde(s: &str) -> Option<Evidencia> {
        match s {
            "solida" => Some(Evidencia::Solida),
            "debil" => Some(Evidencia::Debil),
            "placebo" => Some(Evidencia::Placebo),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modulo {
    Energia,
    Prioridad,
    Procesos,
    Fortnite,
    Nvidia,
}

impl Modulo {
    pub fn texto(self) -> &'static str {
        match self {
            Modulo::Energia => "Energía",
            Modulo::Prioridad => "Prioridad de CPU",
            Modulo::Procesos => "Procesos en segundo plano",
            Modulo::Fortnite => "Fortnite (.ini)",
            Modulo::Nvidia => "NVIDIA",
        }
    }
}

/// Un cambio del plan: qué ajuste, a qué valor y con qué respaldo.
#[derive(Clone, Debug)]
pub struct Cambio {
    pub modulo: Modulo,
    pub etiqueta: String,
    pub ajuste: Ajuste,
    pub valor: String,
    pub evidencia: Evidencia,
}

/// Fila de la vista previa: ajuste | valor actual | valor nuevo | evidencia.
#[derive(Clone, Debug)]
pub struct Fila {
    pub modulo: Modulo,
    pub etiqueta: String,
    pub actual: Option<String>,
    pub nuevo: String,
    pub evidencia: Evidencia,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Estado {
    Aplicado,
    /// Ya tenía el valor pedido: no se toca ni se registra.
    SinCambio,
    /// No se aplicó (clave inexistente, juego abierto, error de escritura).
    Saltado(String),
    /// Se escribió pero la lectura posterior no coincidió: se revirtió.
    Revertido(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entrada {
    ajuste: Ajuste,
    etiqueta: String,
    original: Option<String>,
    aplicado: String,
}

/// Resultado de una restauración, con las etiquetas de cada ajuste.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Informe {
    pub restaurados: Vec<String>,
    /// El usuario cambió el valor durante la sesión: se conserva el suyo.
    pub conservados: Vec<String>,
    /// No se pudo restaurar todavía (por ejemplo, el juego sigue abierto).
    pub pendientes: Vec<String>,
}

pub struct Sesion {
    backend: Box<dyn Backend>,
    journal: PathBuf,
    entradas: Vec<Entrada>,
    notas: Vec<(String, String)>,
}

fn igual(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        (None, None) => true,
        _ => false,
    }
}

fn escapar(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn desescapar(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            Some(otro) => o.push(otro),
            None => {}
        }
    }
    o
}

impl Sesion {
    pub fn nueva(backend: Box<dyn Backend>, journal: PathBuf) -> Sesion {
        Sesion {
            backend,
            journal,
            entradas: Vec::new(),
            notas: Vec::new(),
        }
    }

    /// Carga el journal de una sesión anterior (cierre sucio). `None` si no hay nada que restaurar.
    pub fn cargar(backend: Box<dyn Backend>, journal: PathBuf) -> Res<Option<Sesion>> {
        let texto = match std::fs::read_to_string(&journal) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(AppError::io("leer el journal")(e)),
        };
        let mut s = Sesion::nueva(backend, journal);
        for linea in texto
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let c: Vec<String> = linea.split('\t').map(desescapar).collect();
            match (c.first().map(String::as_str), c.len()) {
                (Some("a"), 9) => s.entradas.push(Entrada {
                    ajuste: Ajuste::desde_campos(&c[1..5])?,
                    etiqueta: c[5].clone(),
                    original: (c[6] == "1").then(|| c[7].clone()),
                    aplicado: c[8].clone(),
                }),
                (Some("n"), 3) => s.notas.push((c[1].clone(), c[2].clone())),
                // Una línea cortada (corte de luz a mitad de escritura) se ignora: el ajuste
                // correspondiente todavía no se había modificado.
                _ => {}
            }
        }
        Ok(if s.entradas.is_empty() && s.notas.is_empty() {
            None
        } else {
            Some(s)
        })
    }

    /// Reescribe el journal completo y lo sincroniza a disco antes de devolver.
    fn guardar(&self) -> Res<()> {
        let mut texto = String::from(CABECERA);
        texto.push('\n');
        for e in &self.entradas {
            let [t, p1, p2, p3] = e.ajuste.campos();
            let campos = [
                "a",
                &t,
                &p1,
                &p2,
                &p3,
                &e.etiqueta,
                if e.original.is_some() { "1" } else { "0" },
                e.original.as_deref().unwrap_or(""),
                &e.aplicado,
            ];
            texto.push_str(&campos.map(escapar).join("\t"));
            texto.push('\n');
        }
        for (k, v) in &self.notas {
            texto.push_str(&["n", k, v].map(escapar).join("\t"));
            texto.push('\n');
        }
        let tmp = self.journal.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp).map_err(AppError::io("crear el journal"))?;
        f.write_all(texto.as_bytes())
            .map_err(AppError::io("escribir el journal"))?;
        f.sync_all()
            .map_err(AppError::io("sincronizar el journal"))?;
        drop(f);
        std::fs::rename(&tmp, &self.journal).map_err(AppError::io("reemplazar el journal"))
    }

    fn borrar_journal(&self) {
        let _ = std::fs::remove_file(&self.journal);
    }

    pub fn journal(&self) -> &Path {
        &self.journal
    }

    pub fn vacia(&self) -> bool {
        self.entradas.is_empty()
    }

    /// Guarda un dato de la sesión en el journal (por ejemplo el orden de la prueba a ciegas).
    pub fn anotar(&mut self, clave: &str, valor: &str) -> Res<()> {
        self.notas.retain(|(k, _)| k != clave);
        self.notas.push((clave.to_string(), valor.to_string()));
        self.guardar()
    }

    pub fn nota(&self, clave: &str) -> Option<&str> {
        self.notas
            .iter()
            .find(|(k, _)| k == clave)
            .map(|(_, v)| v.as_str())
    }

    /// Vista previa (y --dry-run): lee el estado actual sin modificar nada.
    pub fn previsualizar(&self, plan: &[Cambio]) -> Vec<Fila> {
        plan.iter()
            .map(|c| Fila {
                modulo: c.modulo,
                etiqueta: c.etiqueta.clone(),
                actual: self.backend.leer(&c.ajuste).ok().flatten(),
                nuevo: c.valor.clone(),
                evidencia: c.evidencia,
            })
            .collect()
    }

    /// Aplica un cambio: journal a disco ANTES de modificar, luego escribir y leer de vuelta.
    pub fn aplicar(&mut self, c: &Cambio) -> Res<Estado> {
        let actual = match self.backend.leer(&c.ajuste) {
            Ok(v) => v,
            Err(e) => return Ok(Estado::Saltado(e.to_string())),
        };
        if actual.is_none() && !c.ajuste.se_puede_crear() {
            return Ok(Estado::Saltado("la clave no existe en este equipo".into()));
        }
        if igual(actual.as_deref(), Some(&c.valor)) {
            return Ok(Estado::SinCambio);
        }
        // Si el ajuste ya estaba en el journal, se conserva el original de la primera vez.
        let previa = self.entradas.iter().position(|e| e.ajuste == c.ajuste);
        let original = match previa {
            Some(i) => self.entradas.remove(i).original,
            None => actual,
        };
        self.entradas.push(Entrada {
            ajuste: c.ajuste.clone(),
            etiqueta: c.etiqueta.clone(),
            original: original.clone(),
            aplicado: c.valor.clone(),
        });
        self.guardar()?;

        let motivo = match self.backend.escribir(&c.ajuste, Some(&c.valor)) {
            Err(e) => Some(Estado::Saltado(e.to_string())),
            Ok(()) => match self.backend.leer(&c.ajuste) {
                Ok(leido) if igual(leido.as_deref(), Some(&c.valor)) => None,
                Ok(leido) => Some(Estado::Revertido(format!(
                    "se leyó {} en lugar de {}",
                    leido.as_deref().unwrap_or("(nada)"),
                    c.valor
                ))),
                Err(e) => Some(Estado::Revertido(e.to_string())),
            },
        };
        let Some(fallo) = motivo else {
            return Ok(Estado::Aplicado);
        };
        // No quedó como se pidió: volver al original y sacarlo del journal.
        if self
            .backend
            .escribir(&c.ajuste, original.as_deref())
            .is_ok()
        {
            self.entradas.pop();
            self.guardar()?;
        }
        Ok(fallo)
    }

    /// Restaura en orden inverso los ajustes que cumplen `filtro`. Tres vías por ajuste:
    /// actual == aplicado -> vuelve el original; actual == original -> nada que hacer;
    /// otro valor -> lo cambió el usuario: se conserva y se informa.
    /// Idempotente. El journal se borra solo si no quedó nada pendiente.
    pub fn restaurar_si(&mut self, filtro: impl Fn(&Ajuste) -> bool) -> Informe {
        let mut inf = Informe::default();
        let mut quedan = Vec::new();
        while let Some(e) = self.entradas.pop() {
            if !filtro(&e.ajuste) {
                quedan.push(e);
                continue;
            }
            let es_proceso = matches!(e.ajuste, Ajuste::Proceso { .. });
            match self.backend.leer(&e.ajuste) {
                // Un proceso que ya terminó o está protegido no se restaura ni es un fallo.
                Ok(None) | Err(_) if es_proceso => inf.restaurados.push(e.etiqueta),
                Err(_) => {
                    inf.pendientes.push(e.etiqueta.clone());
                    quedan.push(e);
                }
                Ok(actual) if igual(actual.as_deref(), e.original.as_deref()) => {
                    inf.restaurados.push(e.etiqueta)
                }
                Ok(actual) if igual(actual.as_deref(), Some(&e.aplicado)) => {
                    match self.backend.escribir(&e.ajuste, e.original.as_deref()) {
                        Ok(()) => inf.restaurados.push(e.etiqueta),
                        Err(_) if es_proceso => inf.restaurados.push(e.etiqueta),
                        Err(_) => {
                            inf.pendientes.push(e.etiqueta.clone());
                            quedan.push(e);
                        }
                    }
                }
                Ok(_) => inf.conservados.push(e.etiqueta),
            }
        }
        quedan.reverse();
        self.entradas = quedan;
        if self.entradas.is_empty() {
            self.notas.clear();
            self.borrar_journal();
        } else if self.guardar().is_err() {
            inf.pendientes
                .push("journal (no se pudo actualizar)".into());
        }
        inf
    }

    pub fn restaurar(&mut self) -> Informe {
        self.restaurar_si(|_| true)
    }
}

// ------------------------------------------------------------ sesión activa del proceso

static ACTIVA: Mutex<Option<Sesion>> = Mutex::new(None);

/// Registra la sesión del proceso; desde acá la alcanzan los handlers de cierre.
pub fn activar(s: Sesion) {
    *ACTIVA.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

/// Ejecuta `f` sobre la sesión activa, si hay una.
pub fn con_sesion<R>(f: impl FnOnce(&mut Sesion) -> R) -> Option<R> {
    ACTIVA
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .map(f)
}

/// Restaura todo lo que aplicó la sesión activa. Idempotente y thread-safe.
/// Pensada para handlers de cierre: no pide entrada ni reintenta; si el candado está
/// tomado (por ejemplo un panic en medio de `aplicar`) espera como mucho 1,5 s y
/// devuelve `None`: en ese caso el vigía o el journal completan la restauración.
pub fn restore_all() -> Option<Informe> {
    for _ in 0..150 {
        let mut guardia = match ACTIVA.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        let inf = guardia.as_mut()?.restaurar();
        if inf.pendientes.is_empty() {
            *guardia = None;
        }
        return Some(inf);
    }
    None
}

/// Guard: al salir de alcance (salida normal o desenrollado por panic) restaura todo.
pub struct Guardia;
impl Drop for Guardia {
    fn drop(&mut self) {
        restore_all();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// Backend simulado: un mapa en memoria. No toca el registro ni archivos reales.
    #[derive(Clone, Default)]
    pub struct Simulado {
        pub estado: Arc<Mutex<HashMap<String, String>>>,
        /// Si está activo, escribir en el .ini falla como si el juego estuviera abierto.
        pub juego_abierto: Arc<Mutex<bool>>,
        /// Si está activo, las escrituras "se pierden" (para probar la verificación).
        pub ignora_escrituras: Arc<Mutex<bool>>,
    }

    fn clave(a: &Ajuste) -> String {
        a.campos().join("|")
    }

    impl Simulado {
        pub fn con(pares: &[(&Ajuste, &str)]) -> Simulado {
            let s = Simulado::default();
            for (a, v) in pares {
                s.poner(a, Some(v));
            }
            s
        }
        pub fn poner(&self, a: &Ajuste, v: Option<&str>) {
            let mut m = self.estado.lock().unwrap();
            match v {
                Some(v) => m.insert(clave(a), v.to_string()),
                None => m.remove(&clave(a)),
            };
        }
        pub fn ver(&self, a: &Ajuste) -> Option<String> {
            self.estado.lock().unwrap().get(&clave(a)).cloned()
        }
    }

    impl Backend for Simulado {
        fn leer(&self, a: &Ajuste) -> Res<Option<String>> {
            Ok(self.ver(a))
        }
        fn escribir(&self, a: &Ajuste, valor: Option<&str>) -> Res<()> {
            if matches!(a, Ajuste::Ini { .. }) && *self.juego_abierto.lock().unwrap() {
                return Err(AppError::JuegoAbierto);
            }
            if !*self.ignora_escrituras.lock().unwrap() {
                self.poner(a, valor);
            }
            Ok(())
        }
    }

    pub fn journal_temporal(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("broukenfps-test-{}-{nombre}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let j = d.join("session.txt");
        let _ = std::fs::remove_file(&j);
        j
    }

    fn ini(clave: &str) -> Ajuste {
        Ajuste::Ini {
            ruta: "x.ini".into(),
            seccion: "S".into(),
            clave: clave.into(),
        }
    }

    fn cambio(a: Ajuste, valor: &str) -> Cambio {
        Cambio {
            modulo: Modulo::Fortnite,
            etiqueta: format!("{a:?}"),
            ajuste: a,
            valor: valor.into(),
            evidencia: Evidencia::Solida,
        }
    }

    #[test]
    fn aplicar_y_revertir_dos_veces() {
        let sim = Simulado::con(&[
            (&Ajuste::PlanEnergia, "equilibrado"),
            (&ini("vsync"), "True"),
        ]);
        let j = journal_temporal("aplicar");
        let mut s = Sesion::nueva(Box::new(sim.clone()), j.clone());

        assert_eq!(
            s.aplicar(&cambio(Ajuste::PlanEnergia, "alto")).unwrap(),
            Estado::Aplicado
        );
        assert_eq!(
            s.aplicar(&cambio(ini("vsync"), "False")).unwrap(),
            Estado::Aplicado
        );
        // IFEO no existía: se crea, y restaurar debe borrarla.
        assert_eq!(
            s.aplicar(&cambio(Ajuste::Ifeo, "6")).unwrap(),
            Estado::Aplicado
        );
        assert!(j.exists());
        assert_eq!(sim.ver(&Ajuste::Ifeo).as_deref(), Some("6"));

        let inf = s.restaurar();
        assert_eq!(inf.restaurados.len(), 3);
        assert!(inf.pendientes.is_empty() && inf.conservados.is_empty());
        assert_eq!(
            sim.ver(&Ajuste::PlanEnergia).as_deref(),
            Some("equilibrado")
        );
        assert_eq!(sim.ver(&ini("vsync")).as_deref(), Some("True"));
        assert_eq!(sim.ver(&Ajuste::Ifeo), None);
        assert!(
            !j.exists(),
            "el journal se borra cuando la restauración termina bien"
        );

        // Idempotente: restaurar otra vez no hace nada.
        assert_eq!(s.restaurar(), Informe::default());
    }

    #[test]
    fn clave_ausente_o_valor_igual_no_se_tocan() {
        let sim = Simulado::con(&[(&ini("vsync"), "False")]);
        let mut s = Sesion::nueva(Box::new(sim.clone()), journal_temporal("ausente"));
        assert!(matches!(
            s.aplicar(&cambio(ini("inexistente"), "1")).unwrap(),
            Estado::Saltado(_)
        ));
        assert_eq!(
            sim.ver(&ini("inexistente")),
            None,
            "nunca se agregan claves a ciegas"
        );
        assert_eq!(
            s.aplicar(&cambio(ini("vsync"), "false")).unwrap(),
            Estado::SinCambio
        );
        assert!(s.vacia());
    }

    #[test]
    fn tres_vias_conserva_el_cambio_del_usuario() {
        let sim = Simulado::con(&[(&ini("fps"), "60"), (&ini("vsync"), "True")]);
        let mut s = Sesion::nueva(Box::new(sim.clone()), journal_temporal("tresvias"));
        s.aplicar(&cambio(ini("fps"), "120")).unwrap();
        s.aplicar(&cambio(ini("vsync"), "False")).unwrap();
        // El usuario cambia el límite de FPS desde el menú del juego durante la sesión.
        sim.poner(&ini("fps"), Some("144"));

        let inf = s.restaurar();
        assert_eq!(inf.conservados.len(), 1);
        assert_eq!(inf.restaurados.len(), 1);
        assert_eq!(
            sim.ver(&ini("fps")).as_deref(),
            Some("144"),
            "se conserva el valor del usuario"
        );
        assert_eq!(sim.ver(&ini("vsync")).as_deref(), Some("True"));
    }

    #[test]
    fn verificacion_fallida_revierte_y_no_deja_journal() {
        let sim = Simulado::con(&[(&Ajuste::PlanEnergia, "equilibrado")]);
        *sim.ignora_escrituras.lock().unwrap() = true;
        let j = journal_temporal("verif");
        let mut s = Sesion::nueva(Box::new(sim.clone()), j);
        assert!(matches!(
            s.aplicar(&cambio(Ajuste::PlanEnergia, "alto")).unwrap(),
            Estado::Revertido(_)
        ));
        assert!(s.vacia());
    }

    #[test]
    fn recupera_desde_journal_de_cierre_sucio() {
        let sim = Simulado::con(&[(&ini("a\tb"), "1"), (&Ajuste::PlanEnergia, "p")]);
        let j = journal_temporal("sucio");
        {
            let mut s = Sesion::nueva(Box::new(sim.clone()), j.clone());
            s.aplicar(&cambio(ini("a\tb"), "2")).unwrap();
            s.aplicar(&cambio(Ajuste::Ifeo, "6")).unwrap();
            s.anotar("ciega", "BO").unwrap();
            // Se "mata" el proceso: la sesión se descarta sin restaurar.
        }
        assert!(j.exists());
        let mut rec = Sesion::cargar(Box::new(sim.clone()), j.clone())
            .unwrap()
            .unwrap();
        assert_eq!(rec.nota("ciega"), Some("BO"));
        let inf = rec.restaurar();
        assert_eq!(inf.restaurados.len(), 2);
        assert_eq!(sim.ver(&ini("a\tb")).as_deref(), Some("1"));
        assert_eq!(sim.ver(&Ajuste::Ifeo), None);
        assert!(!j.exists());
        assert!(Sesion::cargar(Box::new(sim), j).unwrap().is_none());
    }

    #[test]
    fn juego_abierto_deja_pendiente_y_reintenta() {
        let sim = Simulado::con(&[(&ini("vsync"), "True"), (&Ajuste::PlanEnergia, "p")]);
        let j = journal_temporal("pendiente");
        let mut s = Sesion::nueva(Box::new(sim.clone()), j.clone());
        s.aplicar(&cambio(ini("vsync"), "False")).unwrap();
        s.aplicar(&cambio(Ajuste::PlanEnergia, "alto")).unwrap();

        *sim.juego_abierto.lock().unwrap() = true;
        let inf = s.restaurar();
        assert_eq!(inf.pendientes.len(), 1);
        assert_eq!(
            sim.ver(&Ajuste::PlanEnergia).as_deref(),
            Some("p"),
            "lo demás sí se restaura"
        );
        assert!(j.exists(), "el journal no se borra si quedó algo pendiente");

        *sim.juego_abierto.lock().unwrap() = false;
        let inf = s.restaurar();
        assert!(inf.pendientes.is_empty());
        assert_eq!(sim.ver(&ini("vsync")).as_deref(), Some("True"));
        assert!(!j.exists());
    }

    #[test]
    fn restaurar_parcial_solo_ifeo() {
        let sim = Simulado::con(&[(&Ajuste::PlanEnergia, "p")]);
        let mut s = Sesion::nueva(Box::new(sim.clone()), journal_temporal("parcial"));
        s.aplicar(&cambio(Ajuste::PlanEnergia, "alto")).unwrap();
        s.aplicar(&cambio(Ajuste::Ifeo, "6")).unwrap();
        s.restaurar_si(|a| *a == Ajuste::Ifeo);
        assert_eq!(sim.ver(&Ajuste::Ifeo), None);
        assert_eq!(sim.ver(&Ajuste::PlanEnergia).as_deref(), Some("alto"));
        assert!(!s.vacia());
    }

    #[test]
    fn proceso_terminado_no_es_fallo() {
        let p = Ajuste::Proceso {
            pid: 4242,
            nombre: "x.exe".into(),
        };
        let sim = Simulado::con(&[(&p, "32")]);
        let mut s = Sesion::nueva(Box::new(sim.clone()), journal_temporal("proc"));
        s.aplicar(&cambio(p.clone(), "16384")).unwrap();
        sim.poner(&p, None); // el proceso terminó
        let inf = s.restaurar();
        assert!(inf.pendientes.is_empty() && inf.conservados.is_empty());
    }
}
