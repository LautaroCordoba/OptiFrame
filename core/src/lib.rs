//! Núcleo de BroukenFPS: toda la lógica, la seguridad (journal, vigía, restauración)
//! y la medición. No depende de ninguna interfaz: la CLI y la GUI solo consumen esta API.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod admin;
pub mod backup;
pub mod cleanup;
pub mod compare;
pub mod diagnostics;
pub mod error;
pub mod etw;
pub mod features;
pub mod fortnite_ini;
pub mod hardware;
pub mod historial;
pub mod launcher;
pub mod license;
pub mod lista_blanca;
pub mod logger;
pub mod metrics;
pub mod nvidia;
pub mod partida;
pub mod power;
pub mod priority;
pub mod processes;
pub mod profiles;
pub mod report;
pub mod session;
pub mod sistema;
pub mod telemetry;
pub mod watchdog;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
