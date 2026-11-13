//! Proceso vigía: la misma exe con `--watchdog <pid>`. Espera a que el proceso principal
//! termine por cualquier causa y restaura desde el journal. Sin ventana, CPU ~0 %,
//! visible en el Administrador de tareas y sin ninguna protección contra su cierre.
use crate::error::{AppError, Res};
use crate::lista_blanca::dir_datos;
use crate::session::{Backend, Sesion};
use crate::{logger, processes};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TAREA: &str = "BroukenFPS-Recuperacion";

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

/// Restaura desde el journal. Si algo queda pendiente porque el juego sigue abierto,
/// reintenta cuando se cierra. Devuelve `false` si no había nada que restaurar.
pub fn recuperar(backend: impl Fn() -> Box<dyn Backend>, esperar_juego: bool) -> Res<bool> {
    let journal = ruta_journal()?;
    let Some(mut s) = Sesion::cargar(backend(), journal)? else {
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
    }
}

/// Cuerpo del proceso vigía.
pub fn ejecutar(pid_padre: u32, backend: impl Fn() -> Box<dyn Backend>) {
    esperar_fin(pid_padre);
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

/// Crea (solo con consentimiento explícito) una tarea que ejecuta `--recover` al iniciar
/// sesión, para el caso de corte de luz o de que se maten ambos procesos.
pub fn crear_tarea() -> Res<()> {
    let exe = std::env::current_exe().map_err(AppError::io("ubicar el ejecutable"))?;
    let accion = format!("\"{}\" --recover", exe.display());
    schtasks(&[
        "/create", "/tn", TAREA, "/tr", &accion, "/sc", "onlogon", "/rl", "highest", "/f",
    ])
}

pub fn eliminar_tarea() -> Res<()> {
    if !existe_tarea() {
        return Ok(());
    }
    schtasks(&["/delete", "/tn", TAREA, "/f"])
}

pub fn existe_tarea() -> bool {
    matches!(
        processes::ejecutar(
            "schtasks.exe",
            &["/query", "/tn", TAREA],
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
