//! Log local con fecha y hora (./backup_optimizacion/log.txt) y registro estructurado
//! de sesiones (una línea JSON por sesión, sin datos personales). Nada sale de la PC.
use crate::lista_blanca::dir_datos;
use std::io::Write;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

fn hora_local() -> SYSTEMTIME {
    // SAFETY: SYSTEMTIME es un struct plano; GetLocalTime lo completa.
    unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    }
}

/// "2026-11-13 21:04:05"
pub fn ahora() -> String {
    let t = hora_local();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// "20261113-210405", apto para nombres de archivo.
pub fn ahora_archivo() -> String {
    let t = hora_local();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

fn anexar(archivo: &str, linea: &str) {
    // Un fallo de log nunca debe interrumpir una restauración: se ignora.
    if let Ok(dir) = dir_datos() {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(archivo))
        {
            let _ = writeln!(f, "{linea}");
        }
    }
}

/// Escribe una línea en el log. `nivel`: "OK", "ADVERTENCIA" o "ERROR".
pub fn log(nivel: &str, mensaje: &str) {
    anexar("log.txt", &format!("{} [{nivel}] {mensaje}", ahora()));
}

/// Agrega una línea JSON al registro de sesiones del desarrollador.
pub fn registrar_sesion(json: &str) {
    anexar("sesiones.jsonl", json);
}

/// Escapa un texto para incluirlo entre comillas en JSON.
pub fn json_texto(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}
