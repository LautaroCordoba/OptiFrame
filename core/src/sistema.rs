//! Backend real de la sesión: traduce cada `Ajuste` a su módulo de sistema.
use crate::error::{AppError, Res};
use crate::session::{Ajuste, Backend};
use crate::{fortnite_ini, lista_blanca, nvidia, power, priority, processes};
use std::path::Path;

pub struct SistemaReal;

fn numero(v: &str) -> Res<u32> {
    v.parse()
        .map_err(|_| AppError::Formato(format!("se esperaba un número: {v}")))
}

/// El .ini solo se edita con Fortnite cerrado: el juego lo reescribe al salir. El launcher
/// no lo toca, así que puede estar abierto (si no, restaurar quedaría esperándolo siempre).
fn exigir_juego_cerrado() -> Res<()> {
    if processes::juego_abierto()? {
        return Err(AppError::JuegoAbierto);
    }
    Ok(())
}

impl Backend for SistemaReal {
    fn leer(&self, a: &Ajuste) -> Res<Option<String>> {
        Ok(match a {
            Ajuste::PlanEnergia => Some(power::plan_activo()?),
            Ajuste::Ifeo => priority::leer()?.map(|v| v.to_string()),
            Ajuste::Proceso { pid, nombre } => {
                processes::prioridad(*pid, nombre)?.map(|v| v.to_string())
            }
            Ajuste::Ini {
                ruta,
                seccion,
                clave,
            } => fortnite_ini::leer_clave(Path::new(ruta), seccion, clave)?,
            Ajuste::IniSoloLectura { ruta } => Some(
                if fortnite_ini::solo_lectura(Path::new(ruta))? {
                    "1"
                } else {
                    "0"
                }
                .to_string(),
            ),
            Ajuste::Nvidia => Some(if nvidia::aplicado()? { "1" } else { "0" }.to_string()),
            Ajuste::GpuApp { exe } => lista_blanca::gpu_app_leer(exe)?,
        })
    }

    fn escribir(&self, a: &Ajuste, valor: Option<&str>) -> Res<()> {
        let falta = || AppError::Otro("este ajuste no se puede borrar".into());
        match a {
            Ajuste::PlanEnergia => power::activar(valor.ok_or_else(falta)?),
            Ajuste::Ifeo => priority::escribir(valor.map(numero).transpose()?),
            Ajuste::Proceso { pid, nombre } => {
                processes::fijar_prioridad(*pid, nombre, numero(valor.ok_or_else(falta)?)?)
            }
            Ajuste::Ini {
                ruta,
                seccion,
                clave,
            } => {
                exigir_juego_cerrado()?;
                fortnite_ini::escribir_clave(
                    Path::new(ruta),
                    seccion,
                    clave,
                    valor.ok_or_else(falta)?,
                )
            }
            Ajuste::IniSoloLectura { ruta } => {
                fortnite_ini::fijar_solo_lectura(Path::new(ruta), valor.ok_or_else(falta)? == "1")
            }
            Ajuste::Nvidia => match valor {
                Some("1") => nvidia::aplicar(),
                _ => nvidia::restaurar(),
            },
            Ajuste::GpuApp { exe } => lista_blanca::gpu_app_escribir(exe, valor),
        }
    }
}
