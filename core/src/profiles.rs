//! Perfiles de hardware (archivos de datos con condiciones declarativas), configuración
//! del usuario y armado del plan de cambios. Acá no se modifica nada del sistema.
use crate::error::{AppError, Res};
use crate::features::{habilitada, Funcion, Plan};
use crate::fortnite_ini::{ClaveConocida, Ini};
use crate::hardware::{Fabricante, Ficha};
use crate::historial::Prueba;
use crate::lista_blanca::{dir_datos, dir_programa, DIR_PERFILES};
use crate::processes;
use crate::session::{Ajuste, Cambio, Evidencia, Modulo};
use crate::{power, priority};
use std::path::Path;

const INTEGRADOS: [&str; 2] = [
    include_str!("../../perfiles/i3-7100_gtx1050.txt"),
    include_str!("../../perfiles/conservador.txt"),
];
/// Único perfil probado en hardware real. Todo otro perfil se etiqueta NO VALIDADO.
const ID_VALIDADO: &str = "i3-7100_gtx1050";
const ID_CONSERVADOR: &str = "conservador";

/// Pares clave=valor de un archivo de texto simple (líneas vacías y `#` se ignoran).
pub fn pares(texto: &str) -> Res<Vec<(String, String)>> {
    texto
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .ok_or_else(|| AppError::Formato(format!("línea sin '=': {l}")))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Condicion {
    CpuContiene(String),
    GpuContiene(String),
    GpuFabricante(String),
    HilosMin(u32),
    HilosMax(u32),
    VramMin(u64),
    VramMax(u64),
    Disco(String),
}

impl Condicion {
    fn cumple(&self, f: &Ficha) -> bool {
        let contiene =
            |texto: &str, parte: &str| texto.to_lowercase().contains(&parte.to_lowercase());
        match self {
            Condicion::CpuContiene(p) => contiene(&f.cpu_modelo, p),
            Condicion::GpuContiene(p) => contiene(&f.gpu_modelo, p),
            Condicion::GpuFabricante(p) => f.gpu_fabricante.texto() == p,
            Condicion::HilosMin(n) => f.hilos >= *n,
            Condicion::HilosMax(n) => f.hilos <= *n,
            // Sin VRAM determinada, una condición sobre VRAM no se cumple.
            Condicion::VramMin(n) => f.vram_mb.map(|v| v >= *n).unwrap_or(false),
            Condicion::VramMax(n) => f.vram_mb.map(|v| v <= *n).unwrap_or(false),
            Condicion::Disco(d) => f.disco_juego.texto() == d,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Perfil {
    pub id: String,
    pub nombre: String,
    pub version: u32,
    /// Solo el perfil inicial integrado puede estar validado.
    pub validado: bool,
    condiciones: Vec<Condicion>,
    pub alto_rendimiento: bool,
    pub prioridad_cpu: Option<u32>,
    pub nvidia: bool,
    /// (id de la tabla de claves, valor)
    pub ini: Vec<(String, String)>,
}

impl Perfil {
    pub fn parsear(texto: &str, integrado: bool) -> Res<Perfil> {
        let mut p = Perfil {
            id: String::new(),
            nombre: String::new(),
            version: 0,
            validado: false,
            condiciones: Vec::new(),
            alto_rendimiento: false,
            prioridad_cpu: None,
            nvidia: false,
            ini: Vec::new(),
        };
        let malo = |k: &str, v: &str| AppError::Formato(format!("perfil: {k}={v}"));
        for (k, v) in pares(texto)? {
            let num = || v.parse::<u64>().map_err(|_| malo(&k, &v));
            match k.as_str() {
                "id" => p.id = v,
                "nombre" => p.nombre = v,
                "version" => p.version = num()? as u32,
                "energia" if v == "alto_rendimiento" => p.alto_rendimiento = true,
                "prioridad_cpu" => match num()? as u32 {
                    n @ (priority::ALTA | priority::SOBRE_NORMAL) => p.prioridad_cpu = Some(n),
                    _ => return Err(malo(&k, &v)),
                },
                "nvidia" => p.nvidia = v == "si",
                "cond.cpu_contiene" => p.condiciones.push(Condicion::CpuContiene(v)),
                "cond.gpu_contiene" => p.condiciones.push(Condicion::GpuContiene(v)),
                "cond.gpu_fabricante" => p.condiciones.push(Condicion::GpuFabricante(v)),
                "cond.hilos_min" => p.condiciones.push(Condicion::HilosMin(num()? as u32)),
                "cond.hilos_max" => p.condiciones.push(Condicion::HilosMax(num()? as u32)),
                "cond.vram_mb_min" => p.condiciones.push(Condicion::VramMin(num()?)),
                "cond.vram_mb_max" => p.condiciones.push(Condicion::VramMax(num()?)),
                "cond.disco" => p.condiciones.push(Condicion::Disco(v)),
                _ => match k.strip_prefix("ini.") {
                    Some(id) => p.ini.push((id.to_string(), v)),
                    // Una clave desconocida invalida el perfil: mejor no aplicarlo a medias.
                    None => return Err(malo(&k, &v)),
                },
            }
        }
        if p.id.is_empty() || p.nombre.is_empty() || p.version == 0 {
            return Err(AppError::Formato("perfil sin id, nombre o version".into()));
        }
        p.validado = integrado && p.id == ID_VALIDADO;
        Ok(p)
    }

    pub fn etiqueta(&self) -> &'static str {
        if self.validado {
            "VALIDADO"
        } else {
            "NO VALIDADO"
        }
    }
}

/// Perfiles integrados más los de ./perfiles/*.txt junto al ejecutable. Un archivo
/// externo inválido se informa en `avisos` y se descarta.
pub fn disponibles(avisos: &mut Vec<String>) -> Res<Vec<Perfil>> {
    let mut v = INTEGRADOS
        .iter()
        .map(|t| Perfil::parsear(t, true))
        .collect::<Res<Vec<_>>>()?;
    if let Ok(entradas) = std::fs::read_dir(dir_programa()?.join(DIR_PERFILES)) {
        for ruta in entradas.filter_map(|e| e.ok()).map(|e| e.path()) {
            if ruta.extension().map(|x| x.eq_ignore_ascii_case("txt")) != Some(true) {
                continue;
            }
            let nombre = ruta
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match std::fs::read_to_string(&ruta)
                .map_err(AppError::io("leer perfil"))
                .and_then(|t| Perfil::parsear(&t, false))
            {
                Ok(p) if v.iter().any(|o| o.id == p.id) => {} // el integrado tiene prioridad
                Ok(p) => v.push(p),
                Err(e) => avisos.push(format!("perfil {nombre} descartado: {e}")),
            }
        }
    }
    Ok(v)
}

/// Elige el perfil más específico cuyas condiciones se cumplen todas. Sin coincidencia,
/// el conservador. `forzado` es el id elegido a mano en Configuración.
pub fn elegir<'a>(
    perfiles: &'a [Perfil],
    ficha: &Ficha,
    forzado: Option<&str>,
) -> Option<&'a Perfil> {
    if let Some(p) = forzado.and_then(|id| perfiles.iter().find(|p| p.id == id)) {
        return Some(p);
    }
    perfiles
        .iter()
        .filter(|p| !p.condiciones.is_empty() && p.condiciones.iter().all(|c| c.cumple(ficha)))
        .max_by_key(|p| p.condiciones.len())
        .or_else(|| perfiles.iter().find(|p| p.id == ID_CONSERVADOR))
}

// ---------------------------------------------------------------- configuración

/// Preferencias del usuario (./backup_optimizacion/config.txt).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Perfil elegido a mano; `None` = automático.
    pub perfil: Option<String>,
    pub limite_fps: Option<u32>,
    /// 0 = no tocar la prioridad; 6 = sobre lo normal; 3 = alta. `None` = la del perfil.
    pub prioridad_cpu: Option<u32>,
    /// Nombres de programas a los que bajarles la prioridad durante la sesión.
    pub procesos: Vec<String>,
    /// Programas que el usuario marcó para cerrar al empezar a jugar.
    pub cerrar: Vec<String>,
    pub restaurar_al_cerrar_juego: bool,
    pub solo_lectura: bool,
    pub nvidia: bool,
    /// Múltiplo de la mediana a partir del cual un frame cuenta como pico.
    pub multiplo_pico: f64,
    /// La ventana se minimiza sola a la bandeja cuando arranca Fortnite.
    pub minimizar_sola: bool,
    /// Mide los FPS de cada sesión de juego y la guarda en el historial.
    pub medir_sesion: bool,
    /// Modo completo (desarrollo): activa todas las optimizaciones opcionales salvo NVIDIA, que
    /// tarda y solo se aplica si `nvidia` está activo. También las que son
    /// opcionales (`.ini` en solo lectura, perfil de NVIDIA y bajar la prioridad de los
    /// programas pesados detectados). Sirve para medir el máximo; después se reparte
    /// entre gratis y de pago.
    pub completo: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            perfil: None,
            limite_fps: None,
            prioridad_cpu: None,
            procesos: Vec::new(),
            cerrar: Vec::new(),
            restaurar_al_cerrar_juego: false,
            solo_lectura: false,
            nvidia: false,
            multiplo_pico: 2.5,
            minimizar_sola: true,
            medir_sesion: true,
            completo: true,
        }
    }
}

fn lista(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Config {
    pub fn parsear(texto: &str) -> Config {
        let mut c = Config::default();
        // Una línea inválida se ignora: la configuración nunca debe impedir restaurar.
        for (k, v) in pares(texto).unwrap_or_default() {
            match k.as_str() {
                "perfil" => c.perfil = Some(v).filter(|v| !v.is_empty()),
                "limite_fps" => c.limite_fps = v.parse().ok().filter(|n| (30..=500).contains(n)),
                "prioridad_cpu" => {
                    c.prioridad_cpu = v.parse().ok().filter(|n| [0, 3, 6].contains(n))
                }
                "procesos" => c.procesos = lista(&v),
                "cerrar" => c.cerrar = lista(&v),
                "restaurar_al_cerrar_juego" => c.restaurar_al_cerrar_juego = v == "si",
                "solo_lectura" => c.solo_lectura = v == "si",
                "nvidia" => c.nvidia = v == "si",
                "minimizar_sola" => c.minimizar_sola = v != "no",
                "medir_sesion" => c.medir_sesion = v != "no",
                "completo" => c.completo = v != "no",
                "multiplo_pico" => {
                    c.multiplo_pico = v
                        .parse()
                        .ok()
                        .filter(|n: &f64| *n > 1.0 && *n < 100.0)
                        .unwrap_or(2.5)
                }
                _ => {}
            }
        }
        c
    }

    pub fn serializar(&self) -> String {
        let si = |b: bool| if b { "si" } else { "no" };
        let opt = |o: Option<u32>| o.map(|n| n.to_string()).unwrap_or_default();
        format!(
            "perfil={}\nlimite_fps={}\nprioridad_cpu={}\nprocesos={}\ncerrar={}\nrestaurar_al_cerrar_juego={}\nsolo_lectura={}\nnvidia={}\nmultiplo_pico={}\nminimizar_sola={}\nmedir_sesion={}\ncompleto={}\n",
            self.perfil.clone().unwrap_or_default(),
            opt(self.limite_fps),
            opt(self.prioridad_cpu),
            self.procesos.join(","),
            self.cerrar.join(","),
            si(self.restaurar_al_cerrar_juego),
            si(self.solo_lectura),
            si(self.nvidia),
            self.multiplo_pico,
            si(self.minimizar_sola),
            si(self.medir_sesion),
            si(self.completo)
        )
    }

    pub fn cargar() -> Config {
        dir_datos()
            .ok()
            .and_then(|d| std::fs::read_to_string(d.join("config.txt")).ok())
            .map(|t| Config::parsear(&t))
            .unwrap_or_default()
    }

    pub fn guardar(&self) -> Res<()> {
        std::fs::write(dir_datos()?.join("config.txt"), self.serializar())
            .map_err(AppError::io("guardar la configuración"))
    }
}

// ---------------------------------------------------------------- plan de cambios

/// Qué hacer con el plan de energía activo. Devuelve la etiqueta y el valor que debe quedar
/// (el mismo plan actual si no hay que tocarlo, y entonces la lista dice "ya estaba así").
/// - Personalizado (de un usuario o de una herramienta): nunca se toca.
/// - De fábrica de alto o máximo rendimiento: ya está bien.
/// - De fábrica de menos rendimiento (Equilibrado, Economizador): pasa a Alto rendimiento.
///
/// `None` si no se pudo leer el plan.
fn plan_de_energia(actual: &str) -> Option<(&'static str, String)> {
    if actual.is_empty() {
        return None;
    }
    Some(if !power::es_de_fabrica(actual) {
        ("Plan de energía: personalizado, no se toca", actual.into())
    } else if power::es_maximo(actual) {
        (
            "Plan de energía: ya es de máximo rendimiento",
            actual.into(),
        )
    } else {
        (
            "Plan de energía: alto rendimiento",
            power::ALTO_RENDIMIENTO.into(),
        )
    })
}

/// Gama de la PC, para fijar la resolución 3D.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clase {
    Baja,
    Media,
    Alta,
}

/// Regla propia (heurística, sin respaldo externo; la medición decide): gama baja si la GPU
/// tiene 2 GB de video o menos (o no se sabe), 2 núcleos o menos o menos de 8 GB de RAM; media
/// con hasta 6 GB de video y 4 núcleos o más; alta el resto.
pub fn clase_de(f: &Ficha) -> Clase {
    let vram = f.vram_mb.unwrap_or(0);
    if vram <= 2048 || f.nucleos <= 2 || f.ram_mb < 7500 {
        Clase::Baja
    } else if vram <= 6144 && f.nucleos >= 4 {
        Clase::Media
    } else {
        Clase::Alta
    }
}

/// Resolución 3D fija (en %) para esta PC: 80 en gama baja y 100 en el resto, y un escalón más
/// abajo (-10, o -20) con monitores de 120 Hz (240 Hz) o más, porque sostener más FPS exige
/// más margen. Nunca menos de 70.
pub fn resolucion_3d(f: &Ficha) -> u32 {
    let base = match clase_de(f) {
        Clase::Baja => 80,
        _ => 100,
    };
    let menos = if f.hz >= 240 {
        20
    } else if f.hz >= 120 {
        10
    } else {
        0
    };
    (base - menos).max(70)
}

/// Suma al perfil lo que depende de la PC y de las pruebas: resolución 3D fija, resolución
/// dinámica apagada (cambia la nitidez en plena partida y desparejo el tiempo entre frames),
/// Reflex en On sin Boost (solo NVIDIA) y, si el usuario no fijó uno, el límite de FPS que
/// salen de sus sesiones. Todo pasa igual por la tabla de claves: si la clave no está en el
/// archivo del usuario, se omite.
pub fn completar(perfil: &mut Perfil, cfg: &mut Config, f: &Ficha, pruebas: &[Prueba]) {
    let mut poner = |id: &str, valor: String| {
        if !perfil.ini.iter().any(|(i, _)| i == id) {
            perfil.ini.push((id.to_string(), valor));
        }
    };
    poner("resolucion3d", resolucion_3d(f).to_string());
    poner("resolucion_dinamica", "False".into());
    if f.gpu_fabricante == Fabricante::Nvidia {
        poner("reflex", "True".into());
        poner("reflex_boost", "0".into());
    }
    if cfg.limite_fps.is_none() {
        cfg.limite_fps = crate::historial::limite_sugerido(pruebas, f.hz);
    }
}

/// Arma el plan completo. `omitidos` recibe, en texto, cada ajuste que se salta y por qué
/// (clave ausente, tipo distinto, función fuera del plan contratado).
pub fn armar_plan(
    perfil: &Perfil,
    cfg: &Config,
    plan: Plan,
    ruta_ini: &Path,
    ini: &Ini,
    claves: &[ClaveConocida],
    omitidos: &mut Vec<String>,
) -> Vec<Cambio> {
    let mut v = Vec::new();
    if perfil.alto_rendimiento {
        let actual = power::plan_activo().unwrap_or_default();
        if let Some((etiqueta, valor)) = plan_de_energia(&actual) {
            v.push(Cambio {
                modulo: Modulo::Energia,
                etiqueta: etiqueta.into(),
                ajuste: Ajuste::PlanEnergia,
                valor,
                evidencia: Evidencia::Debil,
            });
        }
    }
    if let Some(n @ (priority::ALTA | priority::SOBRE_NORMAL)) =
        cfg.prioridad_cpu.or(perfil.prioridad_cpu)
    {
        v.push(Cambio {
            modulo: Modulo::Prioridad,
            etiqueta: format!("Prioridad de CPU del juego (IFEO): {}", priority::texto(n)),
            ajuste: Ajuste::Ifeo,
            valor: n.to_string(),
            evidencia: Evidencia::Debil,
        });
    }

    // Módulo Fortnite: el límite de FPS del usuario se suma a los ajustes del perfil.
    let ruta = ruta_ini.to_string_lossy().to_string();
    let mut pedidos = perfil.ini.clone();
    if let Some(fps) = cfg.limite_fps {
        pedidos.push(("limite_fps".into(), fps.to_string()));
    }
    for (id, valor) in pedidos {
        let Some(c) = claves.iter().find(|c| c.id == id) else {
            omitidos.push(format!("{id}: no está en la tabla de claves conocidas"));
            continue;
        };
        let Some(actual) = ini.leer(&c.seccion, &c.clave) else {
            omitidos.push(format!(
                "{}: la clave {} no está en tu archivo",
                c.descripcion, c.clave
            ));
            continue;
        };
        if !c.tipo.coincide(actual) {
            omitidos.push(format!(
                "{}: el valor actual ({actual}) no tiene el tipo esperado",
                c.descripcion
            ));
            continue;
        }
        // La resolución 3D calculada nunca sube la que el usuario ya tiene: queda como está y se
        // muestra como "ya estaba así" (no es una omisión, así que no obliga a confirmar).
        let valor = match (
            id.as_str(),
            actual.trim().parse::<u32>(),
            valor.trim().parse::<u32>(),
        ) {
            ("resolucion3d", Ok(a), Ok(p)) if a <= p => a.to_string(),
            _ => valor,
        };
        let Some(valor) = c.tipo.normalizar(&valor) else {
            omitidos.push(format!(
                "{}: el valor pedido ({valor}) no es válido",
                c.descripcion
            ));
            continue;
        };
        v.push(Cambio {
            modulo: Modulo::Fortnite,
            etiqueta: c.descripcion.clone(),
            ajuste: Ajuste::Ini {
                ruta: ruta.clone(),
                seccion: c.seccion.clone(),
                clave: c.clave.clone(),
            },
            valor,
            evidencia: c.evidencia,
        });
    }
    // Siempre: durante la sesión el .ini queda en solo lectura para que Fortnite no pise lo
    // aplicado, y al terminar vuelve a su estado y valores originales.
    {
        v.push(Cambio {
            modulo: Modulo::Fortnite,
            etiqueta: "Archivo .ini en solo lectura".into(),
            ajuste: Ajuste::IniSoloLectura { ruta },
            valor: "1".into(),
            evidencia: Evidencia::Debil,
        });
    }

    if !cfg.procesos.is_empty() {
        if habilitada(plan, Funcion::Procesos) {
            for p in &processes::listar().unwrap_or_default() {
                let elegido = cfg
                    .procesos
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&p.nombre));
                if !elegido || processes::intocable(&p.nombre) {
                    continue;
                }
                // Cuánto bajar depende del tipo de programa: llamadas y capturas no se tocan.
                let (clase, motivo) = processes::politica(&p.nombre);
                let Some(clase) = clase else {
                    let aviso = format!("{}: {motivo}", p.nombre);
                    if !omitidos.contains(&aviso) {
                        omitidos.push(aviso);
                    }
                    continue;
                };
                v.push(Cambio {
                    modulo: Modulo::Procesos,
                    etiqueta: format!("Prioridad de {} (pid {})", p.nombre, p.pid),
                    ajuste: Ajuste::Proceso {
                        pid: p.pid,
                        nombre: p.nombre.clone(),
                    },
                    valor: clase.to_string(),
                    evidencia: Evidencia::Debil,
                });
            }
        } else {
            omitidos.push("Procesos en segundo plano: no incluido en tu plan".into());
        }
    }
    // Windows: que Fortnite use la GPU de alto rendimiento (importa con GPU integrada y dedicada;
    // con una sola no cambia nada). Efecto al abrir el juego; se revierte al cerrar la sesión.
    // La preferencia se guarda por usuario: con otra cuenta elevada iría a la equivocada.
    if crate::admin::usuario_elevado_distinto() {
        omitidos
            .push("GPU de alto rendimiento: el programa corre con otra cuenta de Windows".into());
    } else if let Ok(Some(carpeta)) = crate::hardware::carpeta_fortnite() {
        let exe = carpeta.join(r"FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe");
        if exe.is_file() {
            v.push(Cambio {
                modulo: Modulo::Fortnite,
                etiqueta: "Fortnite con la GPU de alto rendimiento (Windows)".into(),
                ajuste: Ajuste::GpuApp {
                    exe: exe.to_string_lossy().into_owned(),
                },
                valor: "GpuPreference=2;".into(),
                evidencia: Evidencia::Debil,
            });
        }
    }
    // El perfil de NVIDIA suma cerca de un minuto al abrir y al cerrar el juego: solo si el
    // usuario lo activa (ni siquiera el modo completo lo fuerza).
    if perfil.nvidia && cfg.nvidia {
        if habilitada(plan, Funcion::Nvidia) {
            v.push(Cambio {
                modulo: Modulo::Nvidia,
                etiqueta: "Perfil de NVIDIA para Fortnite (Profile Inspector)".into(),
                ajuste: Ajuste::Nvidia,
                valor: "1".into(),
                evidencia: Evidencia::Debil,
            });
        } else {
            omitidos.push("Perfil de NVIDIA: no incluido en tu plan".into());
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fortnite_ini::claves_conocidas;
    use crate::hardware::tests::{ficha_desconocida, ficha_i3_1050};

    #[test]
    fn la_resolucion_3d_sale_de_la_pc_y_de_los_hz() {
        let mut i3 = ficha_i3_1050();
        assert_eq!(clase_de(&i3), Clase::Baja);
        assert_eq!(resolucion_3d(&i3), 80, "60 Hz: sin ajuste");
        i3.hz = 144;
        assert_eq!(resolucion_3d(&i3), 70, "144 Hz: un escalón menos");
        i3.hz = 240;
        assert_eq!(resolucion_3d(&i3), 70, "nunca menos de 70");
        let mut grande = ficha_desconocida();
        grande.vram_mb = Some(8192);
        assert_eq!(clase_de(&grande), Clase::Alta);
        assert_eq!(resolucion_3d(&grande), 100);
        grande.hz = 144;
        assert_eq!(resolucion_3d(&grande), 90);
    }

    #[test]
    fn completar_suma_lo_de_la_pc_sin_pisar_lo_del_perfil() {
        let mut perfil = Perfil::parsear(INTEGRADOS[0], true).unwrap();
        perfil.ini.push(("resolucion3d".into(), "75".into()));
        let mut cfg = Config::default();
        completar(&mut perfil, &mut cfg, &ficha_i3_1050(), &[]);
        let ids: Vec<&str> = perfil.ini.iter().map(|(i, _)| i.as_str()).collect();
        assert!(ids.contains(&"reflex") && ids.contains(&"resolucion_dinamica"));
        assert!(perfil.ini.contains(&("resolucion3d".into(), "75".into())));
        assert!(perfil.ini.contains(&("reflex_boost".into(), "0".into())));
        assert_eq!(cfg.limite_fps, None, "sin sesiones no hay límite");
        // Sin NVIDIA no se toca Reflex.
        let mut otro = Perfil::parsear(INTEGRADOS[0], true).unwrap();
        completar(&mut otro, &mut Config::default(), &ficha_desconocida(), &[]);
        assert!(!otro.ini.iter().any(|(i, _)| i.starts_with("reflex")));
    }

    /// Prueba manual (solo lectura): el plan que saldría en esta PC con su .ini real.
    /// `cargo test -p optiframe-core plan_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn plan_real() {
        let ficha = Ficha::detectar(None);
        println!(
            "hz: {} | clase: {:?} | resolución 3D calculada: {}",
            ficha.hz,
            clase_de(&ficha),
            resolucion_3d(&ficha)
        );
        let ruta = crate::admin::inis_candidatos().unwrap().remove(0);
        let ini = crate::fortnite_ini::cargar(&ruta).unwrap();
        let mut perfil = Perfil::parsear(INTEGRADOS[0], true).unwrap();
        let mut cfg = Config::default();
        completar(&mut perfil, &mut cfg, &ficha, &[]);
        let mut omitidos = Vec::new();
        let plan = armar_plan(
            &perfil,
            &cfg,
            Plan::Gratis,
            &ruta,
            &ini,
            &claves_conocidas().unwrap(),
            &mut omitidos,
        );
        for c in &plan {
            println!("CAMBIO  {} -> {}", c.etiqueta, c.valor);
        }
        for o in &omitidos {
            println!("OMITIDO {o}");
        }
    }

    #[test]
    fn la_resolucion_calculada_nunca_sube_la_del_usuario() {
        let claves = claves_conocidas().unwrap();
        let mut perfil = Perfil::parsear(INTEGRADOS[0], true).unwrap();
        perfil.ini.clear();
        perfil.ini.push(("resolucion3d".into(), "80".into()));
        let seccion = claves.iter().find(|c| c.id == "resolucion3d").unwrap();
        let texto = format!("[{}]\r\n{}=65\r\n", seccion.seccion, seccion.clave);
        let ini = Ini::parsear(texto.as_bytes()).unwrap();
        let mut omitidos = Vec::new();
        let plan = armar_plan(
            &perfil,
            &Config::default(),
            Plan::Gratis,
            Path::new("C:/x/GameUserSettings.ini"),
            &ini,
            &claves,
            &mut omitidos,
        );
        let c = plan
            .iter()
            .find(|c| c.etiqueta.contains("Resolución 3D"))
            .unwrap();
        assert_eq!(c.valor, "65", "queda como está");
        assert!(omitidos.is_empty(), "no es una omisión: {omitidos:?}");
    }

    fn integrados() -> Vec<Perfil> {
        INTEGRADOS
            .iter()
            .map(|t| Perfil::parsear(t, true).unwrap())
            .collect()
    }

    #[test]
    fn hardware_conocido_elige_el_perfil_validado() {
        let ps = integrados();
        let p = elegir(&ps, &ficha_i3_1050(), None).unwrap();
        assert_eq!((p.id.as_str(), p.etiqueta()), (ID_VALIDADO, "VALIDADO"));
    }

    #[test]
    fn hardware_desconocido_cae_en_conservador_no_validado() {
        let ps = integrados();
        let p = elegir(&ps, &ficha_desconocida(), None).unwrap();
        assert_eq!(
            (p.id.as_str(), p.etiqueta()),
            (ID_CONSERVADOR, "NO VALIDADO")
        );
        assert!(
            !p.alto_rendimiento && p.prioridad_cpu.is_none(),
            "solo ajustes con respaldo sólido"
        );
    }

    #[test]
    fn gana_el_perfil_mas_especifico_y_un_externo_nunca_esta_validado() {
        let mut ps = integrados();
        let externo = "id=i3-7100_gtx1050\nnombre=Copia\nversion=2\ncond.hilos_max=4\n";
        let p = Perfil::parsear(externo, false).unwrap();
        assert!(!p.validado, "un archivo externo no hereda la validación");
        ps.push(
            Perfil::parsear(
                "id=cuatro_hilos\nnombre=X\nversion=1\ncond.hilos_max=4\n",
                false,
            )
            .unwrap(),
        );
        assert_eq!(elegir(&ps, &ficha_i3_1050(), None).unwrap().id, ID_VALIDADO);
        assert_eq!(
            elegir(&ps, &ficha_i3_1050(), Some("cuatro_hilos"))
                .unwrap()
                .id,
            "cuatro_hilos"
        );
    }

    #[test]
    fn el_plan_de_energia_personalizado_no_se_toca() {
        // Personalizado (como el "KernelOS Performance" de esta PC): queda igual.
        let personal = "01001011-0100-1111-0101-001188888884";
        assert_eq!(
            plan_de_energia(personal),
            Some((
                "Plan de energía: personalizado, no se toca",
                personal.to_string()
            ))
        );
        // De fábrica de poco rendimiento: pasa a Alto rendimiento.
        for g in [
            "381b4222-f694-41f0-9685-ff5bb260df2e",
            "a1841308-3541-4fab-bc81-f71556f20b4a",
        ] {
            assert_eq!(plan_de_energia(g).unwrap().1, power::ALTO_RENDIMIENTO);
        }
        // De fábrica de alto o máximo rendimiento: ya está bien.
        assert_eq!(
            plan_de_energia(power::MAXIMO_RENDIMIENTO).unwrap().1,
            power::MAXIMO_RENDIMIENTO
        );
        assert_eq!(
            plan_de_energia(power::ALTO_RENDIMIENTO).unwrap().1,
            power::ALTO_RENDIMIENTO
        );
        // Sin poder leer el plan no se inventa nada.
        assert_eq!(plan_de_energia(""), None);
    }

    #[test]
    fn perfiles_invalidos_se_rechazan() {
        for malo in [
            "nombre=Sin id\nversion=1\n",
            "id=x\nnombre=X\nversion=1\nclave_rara=1\n",
            "id=x\nnombre=X\nversion=1\ncond.hilos_max=muchos\n",
            "id=x\nnombre=X\nversion=1\nprioridad_cpu=4\n",
            "id=x\nnombre=X\nversion=1\nlinea sin igual\n",
        ] {
            assert!(Perfil::parsear(malo, false).is_err(), "{malo}");
        }
    }

    #[test]
    fn config_ida_y_vuelta_e_ignora_basura() {
        let c = Config {
            perfil: Some("conservador".into()),
            limite_fps: Some(120),
            prioridad_cpu: Some(6),
            procesos: vec!["chrome.exe".into(), "discord.exe".into()],
            restaurar_al_cerrar_juego: true,
            ..Config::default()
        };
        assert_eq!(Config::parsear(&c.serializar()), c);
        let c = Config::parsear("limite_fps=9999\nprioridad_cpu=4\nbasura\n");
        assert_eq!(
            c,
            Config::default(),
            "valores fuera de rango (incluido tiempo real) se descartan"
        );
    }

    #[test]
    fn el_plan_salta_claves_faltantes_y_tipos_inesperados() {
        let ini = Ini::parsear(
            b"[ScalabilityGroups]\nsg.ShadowQuality=3\nsg.TextureQuality=alto\n\
              [/Script/FortniteGame.FortGameUserSettings]\nbUseVSync=True\nFrameRateLimit=60.000000\n",
        )
        .unwrap();
        let ps = integrados();
        let perfil = elegir(&ps, &ficha_i3_1050(), None).unwrap();
        let cfg = Config {
            limite_fps: Some(120),
            nvidia: true,
            ..Config::default()
        };
        let mut omitidos = Vec::new();
        let plan = armar_plan(
            perfil,
            &cfg,
            Plan::Gratis,
            Path::new("x.ini"),
            &ini,
            &claves_conocidas().unwrap(),
            &mut omitidos,
        );
        let ini_valores: Vec<(&str, &str)> = plan
            .iter()
            .filter_map(|c| match &c.ajuste {
                Ajuste::Ini { clave, .. } => Some((clave.as_str(), c.valor.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            ini_valores,
            [
                ("sg.ShadowQuality", "0"),
                ("bUseVSync", "False"),
                ("FrameRateLimit", "120.000000")
            ]
        );
        // Distancia, efectos, post-procesado y desenfoque no están; texturas tiene otro tipo.
        assert_eq!(
            omitidos
                .iter()
                .filter(|o| o.contains("no está en tu archivo"))
                .count(),
            4
        );
        assert!(omitidos.iter().any(|o| o.contains("tipo esperado")));
        // El plan gratuito no aplica el módulo NVIDIA y lo dice.
        assert!(!plan.iter().any(|c| c.ajuste == Ajuste::Nvidia));
        assert!(omitidos.iter().any(|o| o.contains("NVIDIA")));
    }
}
