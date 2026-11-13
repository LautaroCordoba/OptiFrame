//! Backend simulado: la interfaz corre completa sin tocar el sistema (`--demo` y tests).
//! Todo lo que muestra va marcado "Datos de ejemplo".
use crate::motor::{
    Diagnostico, Efecto, Fase, Fila, Fin, Inicio, Motor, Optimizacion, VistaPrevia,
};
use brouken_core::profiles::Config;

#[derive(Default)]
pub struct MotorSimulado {
    cfg: Config,
    pub sesion: bool,
    pub juego_abierto: bool,
}

/// (módulo, nombre, antes, después, evidencia, efecto)
type Datos = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Efecto,
);

const PLAN: [Datos; 12] = [
    (
        "Energía",
        "Plan de energía: alto rendimiento",
        "Equilibrado",
        "Alto rendimiento",
        "débil",
        Efecto::Inmediato,
    ),
    (
        "Prioridad de CPU",
        "Prioridad de CPU del juego (IFEO): Sobre lo normal",
        "Sin definir",
        "Sobre lo normal",
        "débil",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Sombras (0 = desactivadas)",
        "3",
        "0",
        "sólida",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Distancia de visión (0 = cerca)",
        "2",
        "0",
        "sólida",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Texturas (0 = bajas)",
        "1",
        "0",
        "débil",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Efectos (0 = bajos)",
        "2",
        "0",
        "sólida",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Post-procesado (0 = bajo)",
        "1",
        "0",
        "sólida",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Desenfoque de movimiento",
        "Activado",
        "Desactivado",
        "débil",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Sincronización vertical",
        "Activado",
        "Desactivado",
        "sólida",
        Efecto::AlAbrirJuego,
    ),
    (
        "Fortnite (.ini)",
        "Archivo .ini en solo lectura",
        "Desactivado",
        "Activado",
        "débil",
        Efecto::Inmediato,
    ),
    (
        "Procesos en segundo plano",
        "Bajar la prioridad de programas en segundo plano",
        "Normal",
        "Bajo lo normal",
        "débil",
        Efecto::Inmediato,
    ),
    (
        "NVIDIA",
        "Perfil de NVIDIA para Fortnite (Profile Inspector)",
        "Desactivado",
        "Activado",
        "débil",
        Efecto::AlAbrirJuego,
    ),
];

fn filas() -> Vec<Fila> {
    PLAN.iter()
        .map(|d| Fila {
            modulo: d.0.into(),
            ajuste: d.1.into(),
            antes: d.2.into(),
            despues: d.3.into(),
            evidencia: d.4.into(),
        })
        .collect()
}

/// La lista de optimizaciones, antes o después de aplicarla.
fn lista(aplicada: bool, modulos: &[String]) -> Vec<Optimizacion> {
    PLAN.iter()
        .filter(|d| modulos.is_empty() || modulos.iter().any(|m| m == d.0))
        .map(|d| {
            let detalle = if d.0 == "Procesos en segundo plano" {
                "4 procesos: brave.exe, chrome.exe, discord.exe, spotify.exe".to_string()
            } else {
                format!("{} → {}", d.2, d.3)
            };
            Optimizacion {
                nombre: d.1.to_string(),
                detalle,
                evidencia: d.4.into(),
                efecto: d.5,
                fase: match (aplicada, d.0 == "NVIDIA") {
                    (false, _) => Fase::Inactiva,
                    (true, true) => Fase::NoAplicada(
                        "falta NVIDIA Profile Inspector: importá el perfil a mano".into(),
                    ),
                    (true, false) => Fase::Aplicada,
                },
            }
        })
        .collect()
}

impl Motor for MotorSimulado {
    fn diagnosticar(&mut self) -> Result<Diagnostico, String> {
        let par = |a: &str, b: &str| (a.to_string(), b.to_string());
        Ok(Diagnostico {
            ficha: vec![
                par("Procesador", "Intel Core i3-7100 (2 núcleos, 4 hilos)"),
                par("Tarjeta de video", "GeForce GTX 1050 (2048 MB, generación pascal)"),
                par("Memoria", "8192 MB, 1 módulo (un solo canal)"),
                par("Disco del juego", "ssd"),
                par("Windows", "Windows 11 (10.0.26100)"),
                par("Plan de energía", "Equilibrado"),
            ],
            perfil: "Core i3-7100 + GeForce GTX 1050 · Validado".into(),
            avisos: vec![
                (true, "Memoria en un solo módulo: funciona en un solo canal y eso limita los FPS mínimos.".into()),
                (false, "Fortnite está en Modo Rendimiento.".into()),
                (true, "4 programa(s) de terceros están usando CPU. Podés bajarles la prioridad desde Configuración.".into()),
            ],
        })
    }

    fn catalogo(&mut self) -> Result<Vec<Optimizacion>, String> {
        Ok(lista(false, &[]))
    }

    fn abrir_juego(&mut self) -> Result<(), String> {
        self.juego_abierto = true;
        Ok(())
    }

    fn vista_previa(&mut self) -> Result<VistaPrevia, String> {
        Ok(VistaPrevia {
            perfil: "Core i3-7100 + GeForce GTX 1050 · Validado".into(),
            filas: filas(),
            // Cuatro avisos, como en una PC real con el modo completo.
            alertas: vec![
                "Discord.exe: es de llamadas: bajarle la prioridad corta el audio.".into(),
                "Epic no tiene una postura oficial sobre cómo se cambia la prioridad de CPU. Podés desactivarlo en Configuración.".into(),
                "el perfil de NVIDIA usa identificadores que no están verificados contra tu driver.".into(),
                "con el archivo en solo lectura Fortnite no puede cambiar de modo ni guardar ajustes del menú durante la sesión.".into(),
            ],
            bloqueo: self.juego_abierto.then(|| "Fortnite o el launcher de Epic están abiertos. Cerralos y volvé a comprobar.".to_string()),
            automatico: true,
            modulos: vec![
                "Energía".into(),
                "Prioridad de CPU".into(),
                "Fortnite (.ini)".into(),
                "Procesos en segundo plano".into(),
                "NVIDIA".into(),
            ],
        })
    }

    fn aplicar(&mut self, modulos: &[String]) -> Result<Inicio, String> {
        if self.juego_abierto {
            return Err(
                "Fortnite o el launcher de Epic están abiertos. Cerralos para empezar.".into(),
            );
        }
        self.sesion = true;
        Ok(Inicio {
            optimizaciones: lista(true, modulos),
            avisos: Vec::new(),
            vigia: true,
        })
    }

    fn detener(&mut self) -> Fin {
        if !self.sesion {
            return Fin::default();
        }
        if self.juego_abierto {
            return Fin {
                pendientes: vec!["Sombras".into()],
                ..Fin::default()
            };
        }
        self.sesion = false;
        Fin {
            restaurados: 5,
            ..Fin::default()
        }
    }

    fn revertir(&mut self) -> Result<Fin, String> {
        Ok(self.detener())
    }

    fn juego_arranco(&mut self) {}

    fn config(&mut self) -> &mut Config {
        &mut self.cfg
    }

    fn guardar_config(&mut self) {}

    fn demo(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// El flujo de la pantalla Sesión, completo, contra el backend simulado.
    #[test]
    fn sesion_simulada_de_punta_a_punta() {
        let mut m = MotorSimulado::default();
        assert!(m.demo());
        assert_eq!(m.diagnosticar().unwrap().ficha.len(), 6);
        let vista = m.vista_previa().unwrap();
        assert!(vista.automatico && vista.bloqueo.is_none());

        // Antes de empezar, todas las optimizaciones figuran como inactivas.
        let antes = m.catalogo().unwrap();
        assert_eq!(antes.len(), 12);
        assert!(antes.iter().all(|o| o.fase == Fase::Inactiva));

        // Solo se aplican los módulos confirmados.
        let inicio = m.aplicar(&["Energía".to_string()]).unwrap();
        assert_eq!(inicio.optimizaciones.len(), 1);
        assert!(inicio.vigia && m.sesion);

        // Con el juego abierto la restauración queda pendiente y la sesión sigue activa.
        m.juego_abierto = true;
        assert!(!m.detener().pendientes.is_empty() && m.sesion);
        m.juego_abierto = false;
        assert_eq!(m.detener().restaurados, 5);
        assert!(!m.sesion);
        // Detener dos veces no hace nada.
        assert_eq!(m.detener().restaurados, 0);
    }

    #[test]
    fn con_el_juego_abierto_la_vista_previa_bloquea() {
        let mut m = MotorSimulado {
            juego_abierto: true,
            ..MotorSimulado::default()
        };
        assert!(m.vista_previa().unwrap().bloqueo.is_some());
        assert!(m.aplicar(&[]).is_err() && !m.sesion);
    }

    #[test]
    fn abrir_el_juego_deja_la_sesion_lista_para_activarse() {
        let mut m = MotorSimulado::default();
        m.aplicar(&[]).unwrap();
        m.abrir_juego().unwrap();
        assert!(m.juego_abierto);
        // La lista aplicada marca lo que no se pudo con su motivo.
        let lista = lista(true, &[]);
        assert!(lista
            .iter()
            .any(|o| matches!(&o.fase, Fase::NoAplicada(m) if m.contains("Profile Inspector"))));
    }
}
