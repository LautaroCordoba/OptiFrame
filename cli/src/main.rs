//! BroukenFPS, interfaz de consola. Toda la lógica vive en `brouken_core`; acá solo hay
//! menú, preguntas y salida por pantalla.
use brouken_core::compare::{orden_ciego, Comparacion, Condicion, Corrida, CORRIDAS_MIN};
use brouken_core::diagnostics::{self, Nivel, PASOS_MANUALES};
use brouken_core::fortnite_ini::{self, ModoRendimiento};
use brouken_core::hardware::{self, Ficha};
use brouken_core::lista_blanca::dir_datos;
use brouken_core::profiles::{self, Config, Perfil};
use brouken_core::report::{self, FilaCambio};
use brouken_core::session::{self, Ajuste, Backend, Cambio, Estado, Informe, Modulo, Sesion};
use brouken_core::sistema::SistemaReal;
use brouken_core::{
    admin, backup, cleanup, etw, historial, license, logger, metrics, nvidia, partida, priority,
    processes, watchdog, VERSION,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::BOOL;
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

fn real() -> Box<dyn Backend> {
    Box::new(SistemaReal)
}

// ---------------------------------------------------------------- entrada y salida

fn ok(m: &str) {
    println!("  OK           {m}");
    logger::log("OK", m);
}
fn adv(m: &str) {
    println!("  ADVERTENCIA  {m}");
    logger::log("ADVERTENCIA", m);
}
fn error(m: &str) {
    println!("  ERROR        {m}");
    logger::log("ERROR", m);
}

fn leer(pregunta: &str) -> String {
    print!("{pregunta}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    // Entrada cerrada o ilegible: no se puede seguir preguntando. Restaurar y salir.
    if !matches!(std::io::stdin().read_line(&mut s), Ok(n) if n > 0) {
        session::restore_all();
        std::process::exit(0);
    }
    // PowerShell antepone una marca BOM al redirigir la entrada.
    s.trim().trim_start_matches('\u{feff}').to_string()
}

/// Confirmación [s/N]: cualquier respuesta que no sea "s" es no.
fn confirma(pregunta: &str) -> bool {
    leer(&format!("{pregunta} [s/N]: ")).eq_ignore_ascii_case("s")
}

fn pausa() {
    leer("\nEnter para continuar...");
}

fn recortar(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

fn titulo(t: &str) {
    println!("\n=== {t} ===");
}

// ---------------------------------------------------------------- estado de la app

/// Lo último que se hizo, para el informe.
#[derive(Default)]
struct Ultima {
    hardware: Vec<(String, String)>,
    perfil: String,
    etiqueta_perfil: &'static str,
    cambios: Vec<FilaCambio>,
    comparacion: Option<Comparacion>,
    notas: Vec<String>,
}

struct App {
    en_seco: bool,
    cfg: Config,
    ultima: Ultima,
    vigia_lanzado: bool,
}

struct Preparado {
    ficha: Ficha,
    perfil: Perfil,
    plan: Vec<Cambio>,
    omitidos: Vec<String>,
    ruta_ini: PathBuf,
}

// ---------------------------------------------------------------- preparación

fn elegir_ini() -> Option<PathBuf> {
    let inis = match admin::inis_candidatos() {
        Ok(v) => v,
        Err(e) => {
            error(&e.to_string());
            return None;
        }
    };
    match inis.len() {
        0 => {
            error("No se encontró GameUserSettings.ini. Abrí Fortnite una vez para que lo cree.");
            None
        }
        1 => inis.into_iter().next(),
        _ => {
            adv("El programa se elevó con una cuenta distinta a la de tu sesión y hay varios usuarios con Fortnite.");
            for (i, p) in inis.iter().enumerate() {
                println!("  {}. {}", i + 1, p.display());
            }
            let n: usize = leer("¿Cuál es el tuyo? Número: ").parse().unwrap_or(0);
            inis.into_iter().nth(n.wrapping_sub(1))
        }
    }
}

fn detectar_ficha() -> Ficha {
    let carpeta = match hardware::carpeta_fortnite() {
        Ok(Some(c)) => Some(c),
        _ => {
            adv("NO VERIFICADO: no se encontró la instalación de Fortnite en los manifiestos del launcher.");
            let r = leer("Carpeta donde está instalado (solo para saber el tipo de disco; Enter para omitir): ");
            (!r.is_empty()).then(|| PathBuf::from(r))
        }
    };
    println!("Analizando el equipo...");
    Ficha::detectar(carpeta.as_deref())
}

/// Espera a que Fortnite y el launcher estén cerrados. `false` si el usuario cancela.
fn esperar_juego_cerrado() -> bool {
    loop {
        let abierto = processes::juego_abierto().unwrap_or(true)
            || processes::launcher_abierto().unwrap_or(true);
        if !abierto {
            return true;
        }
        adv("Fortnite o el launcher de Epic están abiertos. El .ini solo se edita con ambos cerrados.");
        if leer("Cerralos y apretá Enter (o escribí c para cancelar): ").eq_ignore_ascii_case("c")
        {
            return false;
        }
    }
}

fn preparar(app: &App) -> Option<Preparado> {
    let ruta_ini = elegir_ini()?;
    let ficha = detectar_ficha();

    // Modo Rendimiento: solo se detecta. Si no está activo se muestran los pasos manuales.
    let ini = loop {
        let ini = match fortnite_ini::cargar(&ruta_ini) {
            Ok(i) => i,
            Err(e) => {
                error(&e.to_string());
                return None;
            }
        };
        match ini.modo_rendimiento() {
            ModoRendimiento::Activo => break ini,
            ModoRendimiento::Inactivo => {
                adv("Fortnite no está en Modo Rendimiento, y este programa no lo cambia por vos.");
                println!(
                    "  En el juego: Configuración > Video > Modo de renderizado > Rendimiento."
                );
                println!("  Después reiniciá el juego (el primer arranque puede descargar contenido) y cerralo.");
                if leer("Enter cuando lo hayas hecho (o c para cancelar): ")
                    .eq_ignore_ascii_case("c")
                {
                    return None;
                }
            }
            ModoRendimiento::Desconocido => {
                adv("No se pudo determinar el modo de renderizado (la clave no está en tu archivo).");
                if !confirma("¿Continuar igual?") {
                    return None;
                }
                break ini;
            }
        }
    };
    // En --dry-run solo se lee: no hace falta cerrar el juego para ver la vista previa.
    if !app.en_seco && !esperar_juego_cerrado() {
        return None;
    }

    let mut avisos = Vec::new();
    let perfiles = match profiles::disponibles(&mut avisos) {
        Ok(p) => p,
        Err(e) => {
            error(&e.to_string());
            return None;
        }
    };
    avisos.iter().for_each(|a| adv(a));
    let perfil = profiles::elegir(&perfiles, &ficha, app.cfg.perfil.as_deref())?.clone();
    let claves = match fortnite_ini::claves_conocidas() {
        Ok(c) => c,
        Err(e) => {
            error(&e.to_string());
            return None;
        }
    };
    let mut omitidos = Vec::new();
    let plan = profiles::armar_plan(
        &perfil,
        &app.cfg,
        license::plan_actual(),
        &ruta_ini,
        &ini,
        &claves,
        &mut omitidos,
    );
    Some(Preparado {
        ficha,
        perfil,
        plan,
        omitidos,
        ruta_ini,
    })
}

fn vista_previa(p: &Preparado) {
    titulo("Vista previa de cambios");
    println!("Perfil: {} [{}]", p.perfil.nombre, p.perfil.etiqueta());
    let filas = Sesion::nueva(real(), PathBuf::new()).previsualizar(&p.plan);
    println!(
        "\n  {:<46} {:<22} {:<22} EVIDENCIA",
        "AJUSTE", "VALOR ACTUAL", "VALOR NUEVO"
    );
    for f in &filas {
        // Un plan de energía se muestra por nombre, no por GUID.
        let legible = |v: &str| match f.modulo {
            Modulo::Energia => brouken_core::power::nombre(v).to_string(),
            _ => v.to_string(),
        };
        println!(
            "  {:<46} {:<22} {:<22} {}",
            recortar(&f.etiqueta, 46),
            recortar(
                &f.actual
                    .as_deref()
                    .map(legible)
                    .unwrap_or("(no existe)".into()),
                22
            ),
            recortar(&legible(&f.nuevo), 22),
            f.evidencia.texto()
        );
    }
    if filas.is_empty() {
        println!("  (no hay ningún cambio para aplicar)");
    }
    for o in &p.omitidos {
        adv(&format!("Se omite: {o}"));
    }
    if p.plan.iter().any(|c| c.ajuste == Ajuste::Ifeo) {
        adv("La prioridad de CPU usa la clave IFEO PerfOptions. Epic no tiene una postura oficial sobre esta clave: se usa bajo tu responsabilidad.");
    }
    if p.plan
        .iter()
        .any(|c| c.valor == priority::ALTA.to_string() && c.ajuste == Ajuste::Ifeo)
    {
        adv("Prioridad Alta con 2 núcleos puede quitarle CPU a otros procesos, incluido el anticheat.");
    }
    if p.plan.iter().any(|c| c.ajuste == Ajuste::Nvidia) {
        adv("El perfil de NVIDIA usa datos NO VERIFICADOS:");
        nvidia::no_verificado()
            .iter()
            .for_each(|n| println!("               - {n}"));
    }
    if p.plan
        .iter()
        .any(|c| matches!(c.ajuste, Ajuste::IniSoloLectura { .. }))
    {
        adv("Con el .ini en solo lectura Fortnite no puede cambiar de modo ni guardar ajustes del menú durante la sesión.");
    }
}

/// Pide la confirmación: única en modo automático, módulo por módulo en el resto.
fn confirmar(p: &Preparado) -> Vec<Cambio> {
    let automatico = p.perfil.validado && p.ficha.gpu_generacion.is_some() && p.omitidos.is_empty();
    if automatico {
        return if confirma("\nModo automático: ¿aplicar todo lo anterior?") {
            p.plan.clone()
        } else {
            Vec::new()
        };
    }
    println!("\nHardware o perfil NO VALIDADO, o faltan claves: se confirma módulo por módulo.");
    let mut plan = Vec::new();
    for m in [
        Modulo::Energia,
        Modulo::Prioridad,
        Modulo::Fortnite,
        Modulo::Procesos,
        Modulo::Nvidia,
    ] {
        let del_modulo: Vec<Cambio> = p.plan.iter().filter(|c| c.modulo == m).cloned().collect();
        if del_modulo.is_empty() {
            continue;
        }
        println!("\nMódulo {}:", m.texto());
        del_modulo
            .iter()
            .for_each(|c| println!("  - {} -> {}", c.etiqueta, c.valor));
        if confirma("¿Aplicar este módulo?") {
            plan.extend(del_modulo);
        }
    }
    plan
}

// ---------------------------------------------------------------- sesión

/// Backup, journal, vigía y aplicación con verificación. `false` si no se aplicó nada.
fn ejecutar_plan(app: &mut App, p: &Preparado, plan: &[Cambio], silencioso: bool) -> bool {
    if plan.is_empty() {
        return false;
    }
    let journal = match watchdog::ruta_journal() {
        Ok(j) => j,
        Err(e) => {
            error(&e.to_string());
            return false;
        }
    };
    if !silencioso {
        println!("Creando punto de restauración de Windows (puede tardar)...");
    }
    if let Err(e) = backup::punto_restauracion() {
        adv(&format!(
            "{e}. Se continúa: el journal y el backup del .ini siguen protegiendo los cambios."
        ));
    }
    match backup::copiar_ini(&p.ruta_ini) {
        Ok(_) => ok("Copia exacta del .ini guardada en backup_optimizacion."),
        Err(e) => {
            error(&format!(
                "No se pudo hacer el backup del .ini: {e}. No se aplica nada."
            ));
            return false;
        }
    }
    session::activar(Sesion::nueva(real(), journal));
    if !app.vigia_lanzado {
        match watchdog::lanzar() {
            Ok(()) => app.vigia_lanzado = true,
            Err(e) => adv(&format!("No se pudo lanzar el proceso vigía: {e}. Si el programa se cierra a la fuerza, la restauración se hará en el próximo inicio.")),
        }
    }
    let anteriores = Sesion::nueva(real(), PathBuf::new()).previsualizar(plan);
    app.ultima.cambios.clear();
    for (c, previa) in plan.iter().zip(&anteriores) {
        let estado = session::con_sesion(|s| s.aplicar(c))
            .unwrap_or(Ok(Estado::Saltado("sin sesión".into())));
        let texto = match &estado {
            Ok(Estado::Aplicado) => "aplicado y verificado".to_string(),
            Ok(Estado::SinCambio) => "ya tenía ese valor".to_string(),
            Ok(Estado::Saltado(m)) => format!("saltado: {m}"),
            Ok(Estado::Revertido(m)) => format!("revertido: {m}"),
            Err(e) => format!("error de journal: {e}"),
        };
        if !silencioso {
            match estado {
                Ok(Estado::Aplicado | Estado::SinCambio) => ok(&format!("{}: {texto}", c.etiqueta)),
                _ => adv(&format!("{}: {texto}", c.etiqueta)),
            }
        }
        app.ultima
            .cambios
            .push(report::fila(c, previa.actual.as_deref(), &texto));
    }
    app.ultima.hardware = p.ficha.pares();
    app.ultima.perfil = p.perfil.nombre.clone();
    app.ultima.etiqueta_perfil = p.perfil.etiqueta();
    true
}

/// Restaura todo. Si algo queda pendiente porque el juego está abierto, espera a que se cierre.
fn restaurar_todo(app: &mut App, silencioso: bool) -> Informe {
    let mut total = Informe::default();
    let mut habia_sesion = false;
    while let Some(inf) = session::restore_all() {
        habia_sesion = true;
        total.restaurados.extend(inf.restaurados);
        total.conservados.extend(inf.conservados);
        if inf.pendientes.is_empty() {
            break;
        }
        adv(&format!(
            "Pendiente de restaurar: {}.",
            inf.pendientes.join(", ")
        ));
        if !processes::juego_abierto().unwrap_or(false) {
            error("No se pudo restaurar aunque el juego está cerrado. Usá \"Revertir / recuperar ahora\" o reiniciá el programa.");
            total.pendientes = inf.pendientes;
            break;
        }
        println!("  Se reintenta solo cuando cierres Fortnite...");
        while processes::juego_abierto().unwrap_or(false) {
            std::thread::sleep(Duration::from_secs(3));
        }
    }
    if !silencioso {
        if !total.restaurados.is_empty() {
            ok(&format!(
                "Restaurado al estado original: {} ajuste(s).",
                total.restaurados.len()
            ));
        }
        for c in &total.conservados {
            adv(&format!(
                "{c}: lo cambiaste durante la sesión, se conserva tu valor."
            ));
        }
    }
    if habia_sesion {
        app.ultima.notas = total
            .conservados
            .iter()
            .map(|c| {
                format!("{c}: cambiado por el usuario durante la sesión; se conservó su valor.")
            })
            .collect();
        registrar_sesion(app, &total);
    }
    total
}

/// Una línea JSON por sesión para el desarrollador. Sin identificadores ni rutas.
fn registrar_sesion(app: &App, inf: &Informe) {
    report::registrar_sesion(&datos_informe(app), inf);
}

/// Vigila al juego listando procesos cada 5 s (sin abrir handles al juego) hasta que el
/// usuario aprieta Enter.
fn vigilar(restaurar_al_cerrar: bool) {
    let parar = Arc::new(AtomicBool::new(false));
    let parar_hilo = parar.clone();
    let hilo = std::thread::spawn(move || {
        let mut visto = false;
        loop {
            for _ in 0..5 {
                if parar_hilo.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let abierto = processes::juego_abierto().unwrap_or(false);
            if abierto && !visto {
                visto = true;
                // La prioridad se fija al crear el proceso: la clave ya cumplió su función.
                session::con_sesion(|s| s.restaurar_si(|a| *a == Ajuste::Ifeo));
                logger::log(
                    "OK",
                    "Fortnite arrancó: se quitó la clave de prioridad IFEO",
                );
            } else if !abierto && visto {
                visto = false;
                println!("\n  Fortnite se cerró.");
                if restaurar_al_cerrar {
                    session::restore_all();
                    println!("  Se restauró el estado original. Apretá Enter para volver al menú.");
                    return;
                }
            }
        }
    });
    leer("\nSesión activa. Apretá Enter para detener y restaurar: ");
    parar.store(true, Ordering::Relaxed);
    let _ = hilo.join();
}

fn iniciar_sesion(app: &mut App) {
    titulo("Sesión de optimización");
    let Some(p) = preparar(app) else { return };
    vista_previa(&p);
    if app.en_seco {
        println!("\n--dry-run: no se modificó nada.");
        return;
    }
    let plan = confirmar(&p);
    if !ejecutar_plan(app, &p, &plan, false) {
        println!("No se aplicó ningún cambio.");
        return;
    }
    ok("Listo para abrir Fortnite.");
    println!("\nPasos manuales recomendados (el programa no los hace por vos):");
    PASOS_MANUALES.iter().for_each(|m| println!("  - {m}"));
    vigilar(app.cfg.restaurar_al_cerrar_juego);
    restaurar_todo(app, false);
    if confirma("¿Guardar el informe de esta sesión?") {
        guardar_informe(app);
    }
}

// ---------------------------------------------------------------- diagnóstico

fn diagnostico() {
    titulo("Diagnóstico");
    let ficha = detectar_ficha();
    println!("\nAsí está tu PC:");
    ficha
        .pares()
        .iter()
        .for_each(|(k, v)| println!("  {k:<18} {v}"));
    let modo = admin::inis_candidatos()
        .ok()
        .and_then(|v| v.into_iter().next())
        .and_then(|p| fortnite_ini::cargar(&p).ok())
        .map(|i| i.modo_rendimiento());
    println!("\nMidiendo programas en segundo plano...");
    let pesados = processes::pesados(Duration::from_secs(2)).unwrap_or_default();
    let estado = diagnostics::Estado {
        modo_rendimiento: modo,
        juego_abierto: processes::juego_abierto().unwrap_or(false),
        usuario_elevado_distinto: admin::usuario_elevado_distinto(),
        pesados: &pesados,
        ram_libre_mb: hardware::memoria().1,
    };
    println!("\nAvisos:");
    for a in diagnostics::analizar(&ficha, &estado) {
        match a.nivel {
            Nivel::Info => println!("  INFO         {}", a.texto),
            Nivel::Advertencia => println!("  ADVERTENCIA  {}", a.texto),
        }
    }
    let mut avisos = Vec::new();
    if let Ok(ps) = profiles::disponibles(&mut avisos) {
        if let Some(p) = profiles::elegir(&ps, &ficha, None) {
            println!(
                "\nPerfil elegido automáticamente: {} [{}]",
                p.nombre,
                p.etiqueta()
            );
        }
    }
    if !pesados.is_empty() {
        println!("\nProgramas de terceros con más consumo:");
        pesados.iter().take(8).for_each(|p| {
            println!(
                "  {:<32} CPU {:>5.1} %   RAM {:>6} MB",
                recortar(&p.nombre, 32),
                p.cpu_pct,
                p.ram_mb
            )
        });
    }
    println!("\nPasos manuales:");
    PASOS_MANUALES.iter().for_each(|m| println!("  - {m}"));
}

// ---------------------------------------------------------------- tester de FPS

/// `--fps [proceso] [segundos]`: mide los FPS de un proceso en vivo (una línea por segundo),
/// guarda la prueba en el historial y muestra el resumen. No toca el sistema ni la sesión.
fn probar_fps(proceso: &str, segundos: u32) {
    titulo("Tester de FPS");
    let pids = etw::pids_de(proceso);
    if pids.is_empty() {
        error(&format!("{proceso} no está abierto."));
        return;
    }
    let multiplo = Config::cargar().multiplo_pico;
    println!(
        "Midiendo {proceso} durante {segundos} s...
"
    );
    let fin = std::time::Instant::now() + Duration::from_secs(segundos as u64);
    let mut todos: Vec<f64> = Vec::new();
    let r = etw::en_vivo(&pids, Duration::from_secs(1), |nuevos| {
        let ahora = nuevos.len();
        todos.extend(nuevos);
        match metrics::estadisticas(&todos, multiplo) {
            Some(s) => println!(
                "{ahora:>5} FPS | promedio {:>6.1} | 1% low {:>6.1}",
                s.fps_prom, s.low1
            ),
            None => println!("{ahora:>5} FPS"),
        }
        std::time::Instant::now() < fin
    });
    if let Err(e) = r {
        error(&e.to_string());
        return;
    }
    let Some(s) = metrics::estadisticas(&todos, multiplo) else {
        adv("No se recibieron frames: ¿está en el menú o minimizado?");
        return;
    };
    println!(
        "
{} frames | promedio {:.1} FPS | 1% low {:.1} | 0,1% low {:.1} | p99 {:.1} ms | {} picos",
        s.frames, s.fps_prom, s.low1, s.low01, s.p99_ms, s.picos
    );
    match historial::guardar(
        proceso,
        &todos
            .iter()
            .map(|ms| (*ms, partida::Fase::Desconocida))
            .collect::<Vec<_>>(),
        None,
        &[],
    ) {
        Ok(ruta) => ok(&format!("Prueba guardada: {}", ruta.display())),
        Err(e) => error(&e.to_string()),
    }
}

// ---------------------------------------------------------------- comparar

fn capturar_corrida(condicion: Condicion, segundos: u32, cfg: &Config) -> Corrida {
    // El uso de CPU se mide durante toda la captura, en ambas condiciones.
    let cpu = std::thread::spawn(move || metrics::uso_cpu(Duration::from_secs(segundos as u64)));
    let frametimes = match etw::capturar_proceso(processes::JUEGO, segundos) {
        Ok(ft) => ft,
        Err(e) => {
            adv(&e.to_string());
            Vec::new()
        }
    };
    Corrida {
        condicion,
        stats: metrics::estadisticas(&frametimes, cfg.multiplo_pico),
        frametimes,
        cpu_pct: cpu.join().unwrap_or(0.0),
        ram_libre_mb: hardware::memoria().1,
        puntaje: None,
    }
}

fn puntaje(pregunta: &str) -> u8 {
    loop {
        if let Ok(n @ 1..=5) = leer(pregunta).parse::<u8>() {
            return n;
        }
    }
}

fn comparar(app: &mut App) {
    titulo("Comparar antes / después");
    if app.en_seco {
        println!("--dry-run: la comparación necesita aplicar cambios, así que no se ejecuta.");
        return;
    }
    ok("Medidor de FPS propio (ETW pasivo): no necesita PresentMon.");
    let segundos: u32 = leer("Duración de cada corrida en segundos [60]: ")
        .parse()
        .ok()
        .filter(|n| (10..=600).contains(n))
        .unwrap_or(60);
    let ciega = confirma("¿Prueba a ciegas? (el orden se sortea y se revela al final)");
    println!("\nSon {CORRIDAS_MIN} corridas por condición; la primera de cada una se descarta como calentamiento.");
    println!("Jugá siempre la misma escena y con los mismos programas abiertos.");

    let Some(p) = preparar(app) else { return };
    vista_previa(&p);
    let plan = confirmar(&p);
    if plan.is_empty() {
        println!("Sin cambios confirmados no hay nada que comparar.");
        return;
    }
    let orden = if ciega {
        orden_ciego()
    } else {
        [Condicion::Base, Condicion::Optimizada]
    };
    let codigo: String = orden
        .iter()
        .map(|c| if *c == Condicion::Base { 'B' } else { 'O' })
        .collect();
    let mut comp = Comparacion {
        corridas: Vec::new(),
        ciega,
    };

    for (bloque, condicion) in orden.iter().enumerate() {
        println!(
            "\n--- Bloque {} de 2{} ---",
            bloque + 1,
            if ciega {
                String::new()
            } else {
                format!(": sesión {}", condicion.texto())
            }
        );
        println!("Cerrá Fortnite y el launcher para preparar el bloque.");
        if !esperar_juego_cerrado() {
            break;
        }
        if *condicion == Condicion::Optimizada {
            ejecutar_plan(app, &p, &plan, ciega);
            // El orden de la prueba a ciegas queda en el journal.
            session::con_sesion(|s| s.anotar("ciega", &codigo));
        }
        for n in 1..=CORRIDAS_MIN {
            leer(&format!("Corrida {n} de {CORRIDAS_MIN}: abrí Fortnite, entrá a la escena y apretá Enter para medir {segundos} s: "));
            println!("  Midiendo...");
            let mut corrida = capturar_corrida(*condicion, segundos, &app.cfg);
            if ciega {
                corrida.puntaje = Some((
                    puntaje("  Fluidez de 1 a 5: "),
                    puntaje("  Respuesta de 1 a 5: "),
                ));
            } else if let Some(s) = &corrida.stats {
                println!(
                    "  {:.1} FPS promedio, 1 % low {:.1}, {} picos",
                    s.fps_prom, s.low1, s.picos
                );
            }
            comp.corridas.push(corrida);
        }
        if *condicion == Condicion::Optimizada {
            println!("Cerrá Fortnite para restaurar el estado original.");
            restaurar_todo(app, ciega);
        }
    }
    restaurar_todo(app, true);

    titulo("Resultado");
    if ciega {
        let nombres: Vec<&str> = orden.iter().map(|c| c.texto()).collect();
        println!("Orden real de los bloques: {}.", nombres.join(", luego "));
        println!(
            "(Una prueba a ciegas casera no es perfecta: el menú del juego muestra los ajustes.)"
        );
    }
    println!("{}", comp.veredicto_texto());
    app.ultima.comparacion = Some(comp);
    guardar_informe(app);
}

// ---------------------------------------------------------------- configuración

fn configuracion(app: &mut App) {
    loop {
        titulo("Configuración");
        let c = &app.cfg;
        let si = |b: bool| if b { "sí" } else { "no" };
        println!(
            "  1. Perfil: {}",
            c.perfil.as_deref().unwrap_or("automático")
        );
        println!(
            "  2. Límite de FPS: {}",
            c.limite_fps
                .map(|n| n.to_string())
                .unwrap_or_else(|| "no tocar".into())
        );
        println!(
            "  3. Prioridad de CPU del juego: {}",
            match c.prioridad_cpu {
                None => "la del perfil".to_string(),
                Some(0) => "no tocar".into(),
                Some(n) => priority::texto(n).into(),
            }
        );
        println!(
            "  4. Programas a los que bajar la prioridad: {}",
            if c.procesos.is_empty() {
                "ninguno".into()
            } else {
                c.procesos.join(", ")
            }
        );
        println!(
            "  5. Restaurar también cuando Fortnite se cierra: {}",
            si(c.restaurar_al_cerrar_juego)
        );
        println!(
            "  6. .ini en solo lectura durante la sesión: {}",
            si(c.solo_lectura)
        );
        println!("  7. Perfil de NVIDIA (NO VERIFICADO): {}", si(c.nvidia));
        println!(
            "  8. Tarea de recuperación al iniciar sesión: {}",
            si(watchdog::existe_tarea())
        );
        println!("  9. Volver");
        match leer("Opción: ").as_str() {
            "1" => {
                let mut avisos = Vec::new();
                let ps = profiles::disponibles(&mut avisos).unwrap_or_default();
                ps.iter()
                    .for_each(|p| println!("  {} = {} [{}]", p.id, p.nombre, p.etiqueta()));
                let id = leer("Id del perfil (Enter = automático): ");
                app.cfg.perfil = ps.iter().any(|p| p.id == id).then_some(id);
            }
            "2" => {
                println!("Elegí un valor que tu PC sostenga siempre (estabiliza el tiempo entre frames).");
                app.cfg.limite_fps = leer("Límite de FPS, de 30 a 500 (Enter = no tocar): ")
                    .parse()
                    .ok()
                    .filter(|n| (30..=500).contains(n));
            }
            "3" => {
                println!("  0 = no tocar, 6 = sobre lo normal, 3 = alta (con 2 núcleos puede quitarle CPU al anticheat).");
                app.cfg.prioridad_cpu = leer("Valor (Enter = la del perfil): ")
                    .parse()
                    .ok()
                    .filter(|n| [0, 3, 6].contains(n));
            }
            "4" => {
                println!("Midiendo programas en segundo plano...");
                let pesados = processes::pesados(Duration::from_secs(2)).unwrap_or_default();
                pesados.iter().enumerate().for_each(|(i, p)| {
                    println!(
                        "  {}. {:<32} CPU {:>5.1} %   RAM {:>6} MB",
                        i + 1,
                        recortar(&p.nombre, 32),
                        p.cpu_pct,
                        p.ram_mb
                    )
                });
                println!("No se cierran: solo se les baja la prioridad durante la sesión.");
                let elegidos = leer("Números separados por coma (Enter = ninguno): ");
                let mut nombres: Vec<String> = elegidos
                    .split(',')
                    .filter_map(|n| n.trim().parse::<usize>().ok())
                    .filter_map(|n| pesados.get(n.wrapping_sub(1)).map(|p| p.nombre.clone()))
                    .collect();
                nombres.sort();
                nombres.dedup();
                app.cfg.procesos = nombres;
            }
            "5" => app.cfg.restaurar_al_cerrar_juego = !app.cfg.restaurar_al_cerrar_juego,
            "6" => {
                adv("En solo lectura Fortnite no puede cambiar de modo de renderizado ni guardar ajustes del menú.");
                app.cfg.solo_lectura = !app.cfg.solo_lectura;
            }
            "7" => {
                adv("Los ID del perfil de NVIDIA no están verificados contra tu driver. Activalo solo si sabés revisarlo.");
                app.cfg.nvidia = !app.cfg.nvidia;
            }
            "8" => {
                let r = if watchdog::existe_tarea() {
                    watchdog::eliminar_tarea()
                } else if confirma("Crea una tarea de Windows que ejecuta la recuperación al iniciar sesión. ¿Crearla?") {
                    watchdog::crear_tarea()
                } else {
                    Ok(())
                };
                if let Err(e) = r {
                    error(&e.to_string());
                }
            }
            _ => break,
        }
        if let Err(e) = app.cfg.guardar() {
            error(&e.to_string());
        }
    }
}

// ---------------------------------------------------------------- revertir, limpieza, informes

fn revertir(app: &mut App) {
    titulo("Revertir / recuperar ahora");
    let activa = restaurar_todo(app, false);
    match watchdog::recuperar(real, false) {
        Ok(true) => ok("Se restauró una sesión anterior desde el journal."),
        Ok(false) if activa.restaurados.is_empty() => {
            ok("No hay nada que restaurar: el sistema está en su estado original.")
        }
        Ok(false) => {}
        Err(e) => error(&e.to_string()),
    }
    if watchdog::existe_tarea()
        && confirma("¿Eliminar también la tarea de recuperación al iniciar sesión?")
    {
        match watchdog::eliminar_tarea() {
            Ok(()) => ok("Tarea eliminada."),
            Err(e) => error(&e.to_string()),
        }
    }
}

fn limpieza(app: &App) {
    titulo("Limpieza manual");
    println!("No mejora los FPS (evidencia: placebo); solo libera espacio.");
    let carpetas = match cleanup::carpetas() {
        Ok(c) => c,
        Err(e) => return error(&e.to_string()),
    };
    for c in &carpetas {
        let mb = cleanup::medir(&c.ruta) / (1024 * 1024);
        println!(
            "\n{}: {mb} MB{}",
            c.nombre,
            if c.por_defecto {
                ""
            } else {
                " (desactivada por defecto)"
            }
        );
        if let Some(a) = c.advertencia {
            adv(a);
        }
        if app.en_seco {
            println!("  --dry-run: no se borra nada.");
        } else if confirma("¿Limpiar esta carpeta?") {
            match cleanup::limpiar(c) {
                Ok(r) => ok(&format!(
                    "{} MB liberados, {} archivos borrados, {} en uso saltados.",
                    r.bytes_liberados / (1024 * 1024),
                    r.borrados,
                    r.saltados
                )),
                Err(e) => error(&e.to_string()),
            }
        }
    }
}

fn dir_informes() -> Option<PathBuf> {
    let d = dir_datos().ok()?.join("informes");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

fn datos_informe(app: &App) -> report::Datos<'_> {
    let u = &app.ultima;
    report::Datos {
        version: VERSION,
        fecha: logger::ahora(),
        hardware: u.hardware.clone(),
        perfil: u.perfil.clone(),
        etiqueta_perfil: u.etiqueta_perfil,
        cambios: u.cambios.clone(),
        comparacion: u.comparacion.as_ref(),
        notas: u.notas.clone(),
    }
}

fn guardar_informe(app: &App) {
    let html = report::generar(&datos_informe(app));
    let Some(ruta) =
        dir_informes().map(|d| d.join(format!("informe-{}.html", logger::ahora_archivo())))
    else {
        return error("No se pudo crear la carpeta de informes.");
    };
    match std::fs::write(&ruta, html) {
        Ok(()) => ok(&format!(
            "Informe guardado: backup_optimizacion\\informes\\{}",
            nombre(&ruta)
        )),
        Err(e) => error(&format!("No se pudo guardar el informe: {e}")),
    }
}

fn nombre(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn informes(app: &App) {
    titulo("Informes");
    println!("  1. Guardar el informe visual (HTML) de la última sesión o comparación");
    println!("  2. Generar informe de diagnóstico para enviar al desarrollador");
    println!("  3. Ver el historial");
    println!("  4. Borrar el historial");
    let Some(dir) = dir_informes() else {
        return error("No se pudo abrir la carpeta de informes.");
    };
    let historial = || -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    };
    match leer("Opción: ").as_str() {
        "1" if app.ultima.cambios.is_empty() && app.ultima.comparacion.is_none() => {
            println!("Todavía no hay ninguna sesión ni comparación en esta ejecución.")
        }
        "1" => guardar_informe(app),
        "2" => {
            // Solo ficha de hardware y registro de sesiones: sin usuario, rutas ni números de serie.
            let ficha = detectar_ficha();
            let mut texto = format!("BroukenFPS {VERSION}\n\n[equipo]\n");
            ficha
                .pares()
                .iter()
                .for_each(|(k, v)| texto.push_str(&format!("{k}: {v}\n")));
            texto.push_str("\n[sesiones]\n");
            let sesiones = dir_datos()
                .ok()
                .and_then(|d| std::fs::read_to_string(d.join("sesiones.jsonl")).ok())
                .unwrap_or_default();
            let ultimas: Vec<&str> = sesiones.lines().rev().take(20).collect();
            ultimas
                .iter()
                .rev()
                .for_each(|l| texto.push_str(&format!("{l}\n")));
            println!("\nEste es el contenido completo del informe:\n\n{texto}");
            if confirma("¿Guardarlo? (lo enviás vos a mano; el programa no se conecta a internet)")
            {
                let ruta = dir.join(format!("diagnostico-{}.txt", logger::ahora_archivo()));
                match std::fs::write(&ruta, texto) {
                    Ok(()) => ok(&format!(
                        "Guardado: backup_optimizacion\\informes\\{}",
                        nombre(&ruta)
                    )),
                    Err(e) => error(&e.to_string()),
                }
            }
        }
        "3" => {
            let h = historial();
            if h.is_empty() {
                println!("El historial está vacío.");
            }
            h.iter().for_each(|p| println!("  {}", nombre(p)));
        }
        "4" if confirma("¿Borrar todos los informes y capturas guardados?") => {
            historial()
                .iter()
                .for_each(|p| drop(std::fs::remove_file(p)));
            if let Ok(d) = dir_datos() {
                let _ = std::fs::remove_dir_all(d.join("capturas"));
                let _ = std::fs::remove_file(d.join("sesiones.jsonl"));
            }
            ok("Historial borrado.");
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- arranque

/// Ctrl+C, cierre de la ventana, cierre de sesión y apagado: restaurar y dejar que
/// Windows termine el proceso. Sin entrada de usuario ni reintentos largos.
unsafe extern "system" fn al_cerrar(_tipo: u32) -> BOOL {
    session::restore_all();
    0
}

fn instalar_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        // Solo el nombre del archivo fuente: la ruta completa es del equipo donde se compiló.
        let lugar = info
            .location()
            .map(|l| format!("{}:{}", nombre(Path::new(l.file())), l.line()))
            .unwrap_or_default();
        let reporte = format!("{} BroukenFPS {VERSION} panic en {lugar}", logger::ahora());
        logger::log("ERROR", &reporte);
        if let Ok(d) = dir_datos() {
            let _ = std::fs::write(d.join("panic.txt"), &reporte);
        }
        session::restore_all();
        eprintln!("\nERROR inesperado ({lugar}). Se restauró el estado original; el detalle quedó en backup_optimizacion\\panic.txt.");
    }));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tiene = |a: &str| args.iter().any(|x| x == a);

    // Proceso vigía: sin ventana, sin menú, sin interacción.
    if let Some(i) = args.iter().position(|a| a == "--watchdog") {
        if let Some(pid) = args.get(i + 1).and_then(|p| p.parse().ok()) {
            watchdog::ejecutar(pid, real);
        }
        return ExitCode::SUCCESS;
    }

    instalar_panic_hook();
    println!("BroukenFPS {VERSION} - optimizador de sesión para Fortnite");
    println!("Proyecto independiente, no afiliado a Epic Games ni a NVIDIA.\n");
    if !admin::es_admin() {
        println!("ERROR: se necesitan privilegios de administrador. Abrí el programa con \"Ejecutar como administrador\".");
        pausa();
        return ExitCode::FAILURE;
    }
    if let Some(i) = args.iter().position(|a| a == "--fps") {
        let proceso = args.get(i + 1).map_or(processes::JUEGO, String::as_str);
        let segundos = args.get(i + 2).and_then(|s| s.parse().ok()).unwrap_or(60);
        probar_fps(proceso, segundos);
        return ExitCode::SUCCESS;
    }
    let en_seco = tiene("--dry-run");

    // Cierre sucio de una sesión anterior: restaurar PRIMERO.
    if en_seco {
        if watchdog::ruta_journal()
            .map(|j| j.exists())
            .unwrap_or(false)
        {
            adv("Hay una sesión anterior sin restaurar. Sin --dry-run se restauraría ahora.");
        }
    } else {
        match watchdog::recuperar(real, false) {
            Ok(true) => ok("Se encontró una sesión anterior que no se cerró bien y se restauró el estado original."),
            Ok(false) => {}
            Err(e) => error(&format!("Sesión anterior: {e}. Cerrá Fortnite y elegí \"Revertir / recuperar ahora\".")),
        }
    }
    if tiene("--recover") {
        return ExitCode::SUCCESS;
    }

    // SAFETY: `al_cerrar` es una función estática que solo llama a restore_all().
    unsafe { SetConsoleCtrlHandler(Some(al_cerrar), 1) };
    let _guardia = session::Guardia;
    let mut app = App {
        en_seco,
        cfg: Config::cargar(),
        ultima: Ultima::default(),
        vigia_lanzado: false,
    };
    if en_seco {
        println!("Modo --dry-run: se muestra qué se haría, sin modificar nada.");
    }

    loop {
        println!("\n1. Iniciar sesión de optimización");
        println!("2. Diagnóstico");
        println!("3. Comparar antes/después");
        println!("4. Configuración");
        println!("5. Revertir / recuperar ahora");
        println!("6. Limpieza manual");
        println!("7. Generar informe");
        println!("8. Salir (restaura)");
        match leer("Opción: ").as_str() {
            "1" => iniciar_sesion(&mut app),
            "2" => diagnostico(),
            "3" => comparar(&mut app),
            "4" => configuracion(&mut app),
            "5" => revertir(&mut app),
            "6" => limpieza(&app),
            "7" => informes(&app),
            "8" => break,
            _ => println!("Opción no válida."),
        }
    }
    restaurar_todo(&mut app, false);
    ExitCode::SUCCESS
}
