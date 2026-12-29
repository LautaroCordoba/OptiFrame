//! Proceso vigía: la misma exe con `--watchdog <pid>`. Espera a que el proceso principal
//! termine por cualquier causa y restaura desde el journal. Sin ventana, CPU ~0 %,
//! visible en el Administrador de tareas y sin ninguna protección contra su cierre.
use crate::error::{AppError, Res};
use crate::lista_blanca::{dir_datos, dir_protegida};
use crate::session::{Backend, Sesion};
use crate::{instancia, logger, processes};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TAREA: &str = "OptiFrame-Recuperacion";
/// La que creaba el programa con su nombre anterior.
const TAREA_ANTERIOR: &str = "BroukenFPS-Recuperacion";
/// Copia del programa que ejecuta la tarea de recuperación.
pub const COPIA: &str = "recuperar.exe";
/// Junto a la copia: la carpeta de datos del programa que abrió la sesión.
pub const COPIA_DATOS: &str = "recuperar_datos.txt";

pub fn ruta_journal() -> Res<PathBuf> {
    Ok(dir_datos()?.join("session.txt"))
}

/// Lanza el vigía para el proceso actual. Con CREATE_NO_WINDOW tiene su propia consola
/// oculta, así que cerrar la ventana del programa o un Ctrl+C no lo alcanzan.
pub fn lanzar() -> Res<()> {
    let exe = std::env::current_exe().map_err(AppError::io("ubicar el ejecutable"))?;
    Command::new(exe)
        .args(["--watchdog", &std::process::id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(AppError::io("lanzar el proceso vigía"))
}

/// Bloquea hasta que el proceso `pid` termine. Solo pide el derecho SYNCHRONIZE.
fn esperar_fin(pid: u32) {
    // SAFETY: si el proceso ya no existe, OpenProcess devuelve nulo y no hay nada que esperar.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, INFINITE);
            CloseHandle(h);
        }
    }
}

/// Antes de abrir una sesión nueva: restaura lo que haya quedado de otra. Si no se puede, no
/// se empieza: el journal nuevo pisaría los valores originales y el cambio quedaría para
/// siempre.
pub fn preparar_journal(backend: impl Fn() -> Box<dyn Backend>) -> Res<()> {
    if crate::session::con_sesion(|s| !s.vacia()).unwrap_or(false) {
        return Err(AppError::Otro(
            "ya hay una sesión activa: detenela primero".into(),
        ));
    }
    recuperar(backend, false).map(|_| ())
}

/// Restaura desde el journal. Si algo queda pendiente porque el juego sigue abierto,
/// reintenta cuando se cierra. Devuelve `false` si no había nada que restaurar.
pub fn recuperar(backend: impl Fn() -> Box<dyn Backend>, esperar_juego: bool) -> Res<bool> {
    let hubo = recuperar_en(ruta_journal()?, backend, esperar_juego)?;
    // Sin nada pendiente, la tarea de inicio de sesión ya no hace falta.
    if let Err(e) = eliminar_tarea() {
        logger::log("ADVERTENCIA", &format!("tarea de recuperación: {e}"));
    }
    Ok(hubo)
}

fn recuperar_en(
    journal: PathBuf,
    backend: impl Fn() -> Box<dyn Backend>,
    esperar_juego: bool,
) -> Res<bool> {
    let Some(mut s) = Sesion::cargar(backend(), journal.clone())? else {
        return Ok(false);
    };
    let mut intentos_sin_juego = 0;
    loop {
        let inf = s.restaurar();
        logger::log(
            if inf.pendientes.is_empty() {
                "OK"
            } else {
                "ADVERTENCIA"
            },
            &format!(
                "recuperación: {} restaurados, {} conservados, {} pendientes",
                inf.restaurados.len(),
                inf.conservados.len(),
                inf.pendientes.len()
            ),
        );
        if inf.pendientes.is_empty() {
            return Ok(true);
        }
        // Solo se espera al juego: el launcher de Epic suele quedar abierto en la bandeja
        // todo el día y no escribe la configuración del juego.
        let abierto = || processes::juego_abierto().unwrap_or(false);
        // Si el juego está cerrado y aun así falla tres veces, el motivo es otro: se deja
        // el journal para el próximo inicio en vez de girar para siempre.
        if !abierto() {
            intentos_sin_juego += 1;
        }
        if !esperar_juego || intentos_sin_juego >= 3 {
            return Err(AppError::Otro(format!(
                "quedó pendiente de restaurar: {}",
                inf.pendientes.join(", ")
            )));
        }
        // Pausas largas: el vigía no debe consumir CPU mientras se juega.
        std::thread::sleep(Duration::from_secs(5));
        while abierto() {
            std::thread::sleep(Duration::from_secs(5));
        }
        // Si mientras tanto se abrió otra copia, el journal es de ella; y se vuelve a leer
        // para no restaurar con datos viejos.
        if instancia::hay_otra() {
            return Ok(true);
        }
        match Sesion::cargar(backend(), journal.clone())? {
            Some(actual) => s = actual,
            None => return Ok(true),
        }
    }
}

/// Cuerpo del proceso vigía.
pub fn ejecutar(pid_padre: u32, backend: impl Fn() -> Box<dyn Backend>) {
    esperar_fin(pid_padre);
    if instancia::hay_otra() {
        return; // otra copia ya se abrió y recupera ella
    }
    match recuperar(backend, true) {
        Ok(true) => logger::log(
            "OK",
            "vigía: el programa terminó y se restauró el estado original",
        ),
        Ok(false) => {} // journal vacío: el programa ya había restaurado
        Err(e) => logger::log("ERROR", &format!("vigía: {e}")),
    }
}

// ------------------------------------------------- tarea programada de recuperación

/// Mientras hay una sesión: tarea que ejecuta `--recover` al iniciar sesión en Windows, por
/// si se apaga la PC o se corta la luz. Corre con permisos altos, así que ejecuta una copia
/// en Archivos de programa (solo un administrador puede reemplazarla), no el .exe original.
// shortcut: schtasks no permite quitar "no iniciar con batería"; pasar a XML si hay que
// cubrir portátiles desenchufadas.
pub fn proteger_reinicio() -> Res<()> {
    let exe = std::env::current_exe().map_err(AppError::io("ubicar el ejecutable"))?;
    let dir = dir_protegida()?;
    std::fs::create_dir_all(&dir).map_err(AppError::io("crear la carpeta protegida"))?;
    let copia = dir.join(COPIA);
    let original = std::fs::read(&exe).map_err(AppError::io("leer el ejecutable"))?;
    if std::fs::read(&copia).ok().as_ref() != Some(&original) {
        std::fs::write(&copia, original).map_err(AppError::io("copiar el recuperador"))?;
    }
    std::fs::write(
        dir.join(COPIA_DATOS),
        dir_datos()?.to_string_lossy().as_bytes(),
    )
    .map_err(AppError::io("anotar la carpeta de datos"))?;
    let accion = format!("\"{}\" --recover", copia.display());
    schtasks(&[
        "/create", "/tn", TAREA, "/tr", &accion, "/sc", "onlogon", "/rl", "highest", "/f",
    ])
}

pub fn eliminar_tarea() -> Res<()> {
    for tarea in [TAREA, TAREA_ANTERIOR] {
        if existe_tarea(tarea) {
            schtasks(&["/delete", "/tn", tarea, "/f"])?;
        }
    }
    Ok(())
}

fn existe_tarea(tarea: &str) -> bool {
    matches!(
        processes::ejecutar(
            "schtasks.exe",
            &["/query", "/tn", tarea],
            Duration::from_secs(15)
        ),
        Ok((Some(0), _))
    )
}

fn schtasks(args: &[&str]) -> Res<()> {
    match processes::ejecutar("schtasks.exe", args, Duration::from_secs(15))? {
        (Some(0), _) => Ok(()),
        (_, salida) => Err(AppError::Otro(format!(
            "schtasks falló: {}",
            salida.lines().next().unwrap_or("")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{journal_temporal, Simulado};
    use crate::session::{Ajuste, Cambio, Evidencia, Modulo};

    #[test]
    fn lo_pendiente_se_restaura_antes_de_otra_sesion() {
        let sim = Simulado::con(&[(&Ajuste::PlanEnergia, "original")]);
        let j = journal_temporal("antes-de-otra");
        let mut vieja = Sesion::nueva(Box::new(sim.clone()), j.clone());
        vieja
            .aplicar(&Cambio {
                modulo: Modulo::Energia,
                etiqueta: "plan".into(),
                ajuste: Ajuste::PlanEnergia,
                valor: "alto".into(),
                evidencia: Evidencia::Solida,
            })
            .unwrap();
        drop(vieja); // se cortó sin restaurar

        let backend = || Box::new(sim.clone()) as Box<dyn Backend>;
        assert!(recuperar_en(j.clone(), backend, false).unwrap());
        assert_eq!(sim.ver(&Ajuste::PlanEnergia).as_deref(), Some("original"));
        assert!(!j.exists());
    }
}
