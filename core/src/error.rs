//! Tipo de error único del programa.
use std::fmt;

#[derive(Debug)]
pub enum AppError {
    /// Error de E/S con el contexto de qué se intentaba hacer.
    Io {
        contexto: String,
        origen: std::io::Error,
    },
    /// Una función de la API de Windows devolvió un código de error.
    Win32 {
        api: &'static str,
        codigo: u32,
    },
    /// Operación fuera de la lista blanca cerrada (o a través de un enlace simbólico).
    NoPermitido(String),
    /// Datos con un formato inesperado (ini, journal, perfil, CSV).
    Formato(String),
    /// Fortnite o el launcher están abiertos: no se toca el .ini.
    JuegoAbierto,
    /// El proceso no tiene privilegios de administrador.
    NoAdmin,
    Otro(String),
}

pub type Res<T> = Result<T, AppError>;

impl AppError {
    /// Adaptador para `map_err`: `fs::read(p).map_err(AppError::io("leer el journal"))`.
    pub fn io(contexto: impl Into<String>) -> impl FnOnce(std::io::Error) -> AppError {
        let contexto = contexto.into();
        move |origen| AppError::Io { contexto, origen }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Io { contexto, origen } => write!(f, "no se pudo {contexto}: {origen}"),
            AppError::Win32 { api, codigo } => write!(f, "{api} falló con el código {codigo}"),
            AppError::NoPermitido(q) => write!(f, "operación fuera de la lista blanca: {q}"),
            AppError::Formato(q) => write!(f, "formato inesperado: {q}"),
            AppError::JuegoAbierto => write!(f, "Fortnite o el launcher están abiertos"),
            AppError::NoAdmin => write!(f, "se necesitan privilegios de administrador"),
            AppError::Otro(q) => write!(f, "{q}"),
        }
    }
}

impl std::error::Error for AppError {}
