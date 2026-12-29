//! Separa el lobby de la partida mientras se mide. Pasivo: solo LEE el log que Fortnite ya
//! escribe (`%LOCALAPPDATA%\FortniteGame\Saved\Logs\FortniteGame.log`); no abre ni toca el
//! proceso del juego.
//!
//! Marcas del log (verificadas en logs reales):
//! - `LogLoad: LoadMap: /Game/Maps/Frontend...` empieza la carga del lobby.
//! - `LogLoad: LoadMap: <servidor>/<modo>/Maps/<mapa>...` empieza la carga de una partida.
//! - `LogLoad: Took N seconds to LoadMap(...)` la carga terminó.
//!
//! Si no se encuentra el log (instalación distinta) la fase es `Desconocida` y se mide todo
//! junto, sin inventar una separación.
use crate::lista_blanca::{verificar_archivo, Acceso};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fase {
    /// Cargando un mapa: estos frames no se cuentan ni en el lobby ni en la partida.
    Carga,
    Lobby,
    Partida,
    /// No hay log: no se sabe.
    Desconocida,
}

impl Fase {
    /// Letra con la que se guarda en el CSV.
    pub fn letra(self) -> char {
        match self {
            Fase::Carga => 'C',
            Fase::Lobby => 'L',
            Fase::Partida => 'P',
            Fase::Desconocida => 'U',
        }
    }

    pub fn desde_letra(c: &str) -> Fase {
        match c.trim() {
            "C" => Fase::Carga,
            "L" => Fase::Lobby,
            "P" => Fase::Partida,
            _ => Fase::Desconocida,
        }
    }
}

pub struct Detector {
    ruta: Option<PathBuf>,
    pos: u64,
    fase: Fase,
    /// A qué fase pasa cuando termina la carga en curso.
    destino: Fase,
}

impl Default for Detector {
    fn default() -> Detector {
        Detector::nuevo()
    }
}

impl Detector {
    pub fn nuevo() -> Detector {
        let ruta = std::env::var_os("LOCALAPPDATA").map(|d| {
            PathBuf::from(d)
                .join("FortniteGame")
                .join("Saved")
                .join("Logs")
                .join("FortniteGame.log")
        });
        Detector::con_ruta(ruta)
    }

    fn con_ruta(ruta: Option<PathBuf>) -> Detector {
        Detector {
            ruta,
            pos: 0,
            // Hasta ver la primera carga no se sabe dónde estamos.
            fase: Fase::Carga,
            destino: Fase::Lobby,
        }
    }

    fn linea(&mut self, l: &str) {
        if l.contains("LogLoad: LoadMap: ") {
            self.destino = if l.contains("/Game/Maps/Frontend") {
                Fase::Lobby
            } else {
                Fase::Partida
            };
            self.fase = Fase::Carga;
        } else if l.contains("LogLoad: Took ") && l.contains("to LoadMap(") {
            self.fase = self.destino;
        }
    }

    /// Lee lo que el juego escribió desde la última vez y devuelve la fase actual.
    pub fn sondear(&mut self) -> Fase {
        let Some(ruta) = self.ruta.clone() else {
            return Fase::Desconocida;
        };
        // Solo se lee el log del juego (lista blanca); cualquier otra ruta se ignora.
        if verificar_archivo(&ruta, Acceso::Leer).is_err() {
            return Fase::Desconocida;
        }
        let Ok(mut f) = std::fs::File::open(&ruta) else {
            return if self.pos == 0 {
                Fase::Desconocida
            } else {
                self.fase
            };
        };
        let largo = f.metadata().map_or(0, |m| m.len());
        if largo < self.pos {
            // El juego empezó un log nuevo: se vuelve a empezar.
            *self = Detector::con_ruta(Some(ruta));
        }
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return self.fase;
        }
        let mut buf = Vec::new();
        if (&mut f).take(64 << 20).read_to_end(&mut buf).is_err() {
            return self.fase;
        }
        // Solo líneas completas: lo que falta se lee en el próximo sondeo.
        let Some(fin) = buf.iter().rposition(|&b| b == b'\n') else {
            return self.fase;
        };
        self.pos += fin as u64 + 1;
        for l in String::from_utf8_lossy(&buf[..fin]).lines() {
            self.linea(l);
        }
        self.fase
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigue_lobby_carga_y_partida_con_lineas_reales() {
        let mut d = Detector::con_ruta(None);
        assert_eq!(d.fase, Fase::Carga, "antes de ver nada no se sabe");
        let pasos = [
            ("[2026.11.11-07.22.08:984][214]LogLoad: LoadMap: /Game/Maps/Frontend?Name=Player", Fase::Carga),
            ("[2026.11.11-07.22.09:814][214]LogLoad: Took 0.829836 seconds to LoadMap(/Game/Maps/Frontend)", Fase::Lobby),
            ("[2026.11.11-07.31.32:623][744]LogLoad: LoadMap: 203.0.113.7:9011/Delilah/Maps/Delilah_Terrain?EncryptionToken=xxxx", Fase::Carga),
            ("[2026.11.11-07.31.35:229][744]LogLoad: Took 2.606491 seconds to LoadMap(/Delilah/Maps/Delilah_Terrain)", Fase::Partida),
            ("[2026.11.11-07.31.40:000][744]LogGameMode: Display: Match State Changed from WaitingToStart to InProgress", Fase::Partida),
            ("[2026.11.11-07.26.58:279][679]LogLoad: LoadMap: /Game/Maps/Frontend?closed", Fase::Carga),
            ("[2026.11.11-07.27.01:593][679]LogLoad: Took 3.313965 seconds to LoadMap(/Game/Maps/Frontend)", Fase::Lobby),
        ];
        for (l, esperada) in pasos {
            d.linea(l);
            assert_eq!(d.fase, esperada, "{l}");
        }
    }

    #[test]
    fn sin_log_es_desconocida() {
        let mut d = Detector::con_ruta(Some(PathBuf::from(r"C:\no\existe\FortniteGame.log")));
        assert_eq!(d.sondear(), Fase::Desconocida);
        assert_eq!(Detector::con_ruta(None).sondear(), Fase::Desconocida);
    }

    #[test]
    fn lee_el_archivo_por_partes_sin_cortar_lineas() {
        // Dentro de la carpeta del programa, que la lista blanca permite leer.
        let ruta = crate::lista_blanca::dir_programa()
            .unwrap()
            .join(format!("bfps-log-{}.log", std::process::id()));
        std::fs::write(&ruta, "LogLoad: LoadMap: /Game/Maps/Frontend?x\nLogLoad: Took 1 seconds to LoadMap(/Game/Maps/Frontend)\nLogLoad: LoadMap: srv/M/Maps/Map?").unwrap();
        let mut d = Detector::con_ruta(Some(ruta.clone()));
        assert_eq!(d.sondear(), Fase::Lobby, "la última línea está incompleta");
        std::fs::write(&ruta, "LogLoad: LoadMap: /Game/Maps/Frontend?x\nLogLoad: Took 1 seconds to LoadMap(/Game/Maps/Frontend)\nLogLoad: LoadMap: srv/M/Maps/Map?a\nLogLoad: Took 2 seconds to LoadMap(/M/Maps/Map)\n").unwrap();
        assert_eq!(d.sondear(), Fase::Partida);
        std::fs::remove_file(ruta).unwrap();
    }

    /// Prueba manual con los logs reales de esta PC:
    /// `cargo test -p optiframe-core logs_reales -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn logs_reales() {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("FortniteGame/Saved/Logs");
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let mut d = Detector::con_ruta(Some(e.path()));
            let (mut cambios, mut previa) = (Vec::new(), d.fase);
            // Se alimenta línea a línea para ver todas las transiciones.
            let texto = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).to_string();
            for l in texto.lines() {
                d.linea(l);
                if d.fase != previa {
                    previa = d.fase;
                    cambios.push(d.fase.letra());
                }
            }
            println!(
                "{:?}: {}",
                e.file_name(),
                cambios.iter().collect::<String>()
            );
        }
    }

    #[test]
    fn las_letras_van_y_vienen() {
        for f in [Fase::Carga, Fase::Lobby, Fase::Partida, Fase::Desconocida] {
            assert_eq!(Fase::desde_letra(&f.letra().to_string()), f);
        }
    }
}
