//! Bandeja del sistema y comportamiento de la ventana mientras se juega.
//!
//! Reglas: sin overlay, sin ventana "siempre visible", sin avisos que roben el foco.
//! Al arrancar el juego la ventana se oculta (SW_HIDE no activa ni desactiva nada) y al
//! cerrarse reaparece sin activarse (SW_SHOWNOACTIVATE). Oculta no se redibuja.
//! NO VERIFICADO con Fortnite en primer plano.
//!
//! Todas las funciones se llaman desde el hilo de la interfaz.
use optiframe_core::lista_blanca::{ancho, de_ancho};
use optiframe_core::session;
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, EnumThreadWindows,
    FindWindowW, GetCursorPos, GetWindowTextW, LoadIconW, MessageBoxW, RegisterClassW,
    SetForegroundWindow, ShowWindow, TrackPopupMenu, IDI_APPLICATION, MB_ICONERROR, MB_OK,
    MF_STRING, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_ENDSESSION, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

/// Título de la ventana principal (el mismo que en app.slint).
const TITULO: &str = "OptiFrame · Optimizador para Fortnite";
const WM_BANDEJA: u32 = WM_APP + 1;

pub enum Accion {
    Abrir,
    Detener,
}

type AlMenu = Box<dyn Fn(Accion)>;

thread_local! {
    static AL_MENU: RefCell<Option<AlMenu>> = const { RefCell::new(None) };
    /// Ventana oculta que recibe los mensajes de la bandeja y el aviso de fin de sesión.
    static RECEPTORA: Cell<HWND> = const { Cell::new(null_mut()) };
}

fn avisar(a: Accion) {
    AL_MENU.with(|f| {
        if let Some(f) = f.borrow().as_ref() {
            f(a);
        }
    });
}

unsafe extern "system" fn procedimiento(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_BANDEJA if l as u32 == WM_LBUTTONUP => avisar(Accion::Abrir),
        WM_BANDEJA if l as u32 == WM_RBUTTONUP => menu(hwnd),
        // Cierre de sesión o apagado de Windows: restaurar antes de que el proceso termine.
        WM_ENDSESSION if w != 0 => {
            session::restore_all();
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

/// Menú de la bandeja: Abrir ventana y Detener.
unsafe fn menu(hwnd: HWND) {
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    AppendMenuW(m, MF_STRING, 1, ancho("Abrir ventana").as_ptr());
    AppendMenuW(m, MF_STRING, 2, ancho("Detener y restaurar").as_ptr());
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    // Windows exige esto para que el menú se cierre al hacer clic afuera. Solo ocurre
    // cuando el usuario hizo clic en el ícono: no es un robo de foco.
    SetForegroundWindow(hwnd);
    let elegido = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(m);
    match elegido {
        1 => avisar(Accion::Abrir),
        2 => avisar(Accion::Detener),
        _ => {}
    }
}

/// Crea la ventana receptora y registra qué hacer con las acciones del menú.
pub fn instalar(al_menu: impl Fn(Accion) + 'static) {
    AL_MENU.with(|f| *f.borrow_mut() = Some(Box::new(al_menu)));
    let clase = ancho("OptiFrame.Receptora");
    // SAFETY: registro de clase y creación de una ventana sin estilo visible.
    unsafe {
        let instancia = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedimiento),
            hInstance: instancia,
            lpszClassName: clase.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            clase.as_ptr(),
            ancho("OptiFrame (bandeja)").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instancia,
            null(),
        );
        RECEPTORA.with(|r| r.set(hwnd));
    }
}

/// Muestra o quita el ícono de la bandeja.
pub fn icono(visible: bool) {
    let hwnd = RECEPTORA.with(Cell::get);
    if hwnd.is_null() {
        return;
    }
    // SAFETY: estructura plana con su tamaño; el ícono es el genérico del sistema.
    unsafe {
        let mut n: NOTIFYICONDATAW = std::mem::zeroed();
        n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        n.hWnd = hwnd;
        n.uID = 1;
        n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        n.uCallbackMessage = WM_BANDEJA;
        n.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        let texto = ancho("OptiFrame: optimización activa");
        n.szTip[..texto.len()].copy_from_slice(&texto);
        Shell_NotifyIconW(if visible { NIM_ADD } else { NIM_DELETE }, &n);
    }
}

unsafe extern "system" fn buscar(hwnd: HWND, salida: LPARAM) -> i32 {
    let mut titulo = [0u16; 64];
    GetWindowTextW(hwnd, titulo.as_mut_ptr(), titulo.len() as i32);
    if de_ancho(&titulo) == TITULO {
        *(salida as *mut HWND) = hwnd;
        return 0;
    }
    1
}

/// Ventana principal: la de este hilo cuyo título es el de la aplicación.
fn ventana() -> HWND {
    let mut hwnd: HWND = null_mut();
    // SAFETY: `buscar` escribe en `hwnd`, que vive durante la llamada.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(buscar),
            &mut hwnd as *mut HWND as LPARAM,
        )
    };
    hwnd
}

/// Oculta la ventana a la bandeja sin tocar el foco.
pub fn ocultar() {
    let h = ventana();
    if !h.is_null() {
        // SAFETY: handle de una ventana propia.
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

/// Vuelve a mostrar la ventana. Solo se activa si lo pidió el usuario.
pub fn mostrar(activar: bool) {
    let h = ventana();
    if !h.is_null() {
        // SAFETY: handle de una ventana propia.
        unsafe {
            ShowWindow(h, if activar { SW_SHOW } else { SW_SHOWNOACTIVATE });
            if activar {
                SetForegroundWindow(h);
            }
        }
    }
}

/// Mientras el juego está abierto la interfaz le cede el procesador. El proceso vigía
/// es otro proceso y conserva su prioridad normal.
pub fn prioridad_baja(baja: bool) {
    let clase = if baja {
        BELOW_NORMAL_PRIORITY_CLASS
    } else {
        NORMAL_PRIORITY_CLASS
    };
    // SAFETY: pseudo-handle del proceso actual.
    unsafe { SetPriorityClass(GetCurrentProcess(), clase) };
}

/// Trae al frente la ventana de la copia que ya está abierta. `false` si no la encuentra.
pub fn mostrar_otra() -> bool {
    // SAFETY: cadena terminada en nulo; el handle puede ser de otro proceso.
    unsafe {
        let h = FindWindowW(null(), ancho(TITULO).as_ptr());
        if h.is_null() {
            return false;
        }
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
        true
    }
}

/// Mensaje de error antes de que exista la ventana.
pub fn error_fatal(texto: &str) {
    // SAFETY: cadenas terminadas en nulo que viven durante la llamada.
    unsafe {
        MessageBoxW(
            null_mut(),
            ancho(texto).as_ptr(),
            ancho(TITULO).as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}
