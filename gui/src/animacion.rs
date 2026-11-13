//! La única animación de la interfaz: el cambio de caracteres de las manos ASCII.
//!
//! Reglas para que el consumo siga siendo casi cero:
//! - 4 cuadros por segundo, un texto de ~4 KB por cuadro.
//! - Solo corre con la ventana a la vista y sin minimizar.
//! - Se detiene con el juego abierto, con la ventana oculta en la bandeja y en modo ligero.
//! - Detenida, no hay ningún temporizador: se reanuda cuando el usuario vuelve a usar la
//!   ventana (`Estado.despertar`) o cuando la bandeja la muestra.
//!
//! Todo se llama desde el hilo de la interfaz.
use crate::ascii;
use crate::{App, Estado, Tema};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::time::Duration;

/// Tiempo entre cuadros.
const CUADRO: Duration = Duration::from_millis(250);

thread_local! {
    static TEMPORIZADOR: RefCell<Option<Timer>> = const { RefCell::new(None) };
    static FASE: Cell<u32> = const { Cell::new(0) };
}

/// ¿Conviene animar ahora?
fn conviene(app: &App) -> bool {
    let ventana = app.window();
    ventana.is_visible()
        && !ventana.is_minimized()
        && !app.global::<Estado>().get_juego_abierto()
        && !app.global::<Tema>().get_ligero()
}

/// Arranca la animación si no estaba corriendo. Barato si ya corre.
pub fn iniciar(ui: slint::Weak<App>) {
    TEMPORIZADOR.with(|t| {
        let mut t = t.borrow_mut();
        let timer = t.get_or_insert_with(Timer::default);
        if timer.running() {
            return;
        }
        timer.start(TimerMode::Repeated, CUADRO, move || {
            let Some(app) = ui.upgrade() else { return };
            if !conviene(&app) {
                parar();
                return;
            }
            let fase = FASE.with(|f| {
                f.set(f.get().wrapping_add(1));
                f.get()
            });
            let e = app.global::<Estado>();
            e.set_ascii_manos(ascii::manos(fase, e.get_lista_abierta()).into());
        });
    });
}

/// Detiene la animación: sin temporizador no se despierta nada.
pub fn parar() {
    TEMPORIZADOR.with(|t| {
        if let Some(timer) = t.borrow().as_ref() {
            timer.stop();
        }
    });
}
