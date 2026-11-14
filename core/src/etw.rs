//! Medidor de FPS propio: una sesión ETW en tiempo real que escucha los `Present` del
//! proveedor Microsoft-Windows-DXGI. Es pasivo (solo recibe eventos que Windows ya genera):
//! nunca abre, inyecta ni toca el proceso del juego, y no depende de PresentMon.
//!
//! El tiempo entre frames de un proceso es la diferencia entre dos `Present_Start`
//! consecutivos suyos (marcas de tiempo QPC). Crear la sesión exige administrador.
use crate::error::{AppError, Res};
use crate::lista_blanca::ancho;
use crate::processes;
use std::collections::HashMap;
use std::ptr::null;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, QueryAllTracesW,
    StartTraceW, CONTROLTRACE_HANDLE, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD,
    EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_RAW_TIMESTAMP, PROCESS_TRACE_MODE_REAL_TIME, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;

/// Cada captura crea su propia sesión (la medición de la sesión y otra captura pueden coincidir).
static CONTADOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn nombre_sesion() -> String {
    let n = CONTADOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("BroukenFPS-Frames-{}-{n}", std::process::id())
}
/// Microsoft-Windows-DXGI.
const DXGI: GUID = GUID {
    data1: 0xCA11_C036,
    data2: 0x0102,
    data3: 0x4A2D,
    data4: [0xA6, 0xAD, 0xF0, 0x3C, 0xFE, 0xD5, 0xD3, 0xC9],
};
/// `IDXGISwapChain::Present` (inicio).
const PRESENT_INICIO: u16 = 42;
const ERROR_ACCESO: u32 = 5;
const ERROR_YA_EXISTE: u32 = 183;
/// Un hueco más largo que esto (pausa, pantalla de carga) no es un frame: corta la serie.
const HUECO_MAX_MS: f64 = 2000.0;

#[derive(Default)]
struct Datos {
    ultimo: HashMap<u32, i64>,
    frames: HashMap<u32, Vec<f64>>,
    /// Cuántos eventos llegaron de cada (proceso, id de evento): sirve para saber qué emite
    /// un juego cuando no se ven frames.
    eventos: HashMap<(u32, u16), u64>,
}

impl Datos {
    /// Registra un `Present` del proceso `pid` en el instante `ticks` (QPC).
    fn present(&mut self, pid: u32, ticks: i64, ms_por_tick: f64) {
        if let Some(antes) = self.ultimo.insert(pid, ticks) {
            let ms = (ticks - antes) as f64 * ms_por_tick;
            if ms > 0.0 && ms <= HUECO_MAX_MS {
                self.frames.entry(pid).or_default().push(ms);
            }
        }
    }
}

struct Compartido {
    datos: Mutex<Datos>,
    ms_por_tick: f64,
}

/// Se llama en el hilo de `ProcessTrace`, una vez por evento.
unsafe extern "system" fn al_evento(ev: *mut EVENT_RECORD) {
    // SAFETY: Windows pasa un EVENT_RECORD válido; `UserContext` es el `Compartido` que
    // `Captura` mantiene vivo hasta después de cerrar el hilo.
    let ev = &*ev;
    if ev.UserContext.is_null() {
        return;
    }
    let c = &*(ev.UserContext as *const Compartido);
    let id = ev.EventHeader.EventDescriptor.Id;
    if let Ok(mut d) = c.datos.lock() {
        *d.eventos.entry((ev.EventHeader.ProcessId, id)).or_default() += 1;
        if id != PRESENT_INICIO {
            return;
        }
        d.present(
            ev.EventHeader.ProcessId,
            ev.EventHeader.TimeStamp,
            c.ms_por_tick,
        );
    }
}

/// Búfer con `EVENT_TRACE_PROPERTIES` seguido del nombre de la sesión (alineado a 8 bytes).
fn propiedades(largo_nombre: usize) -> Vec<u64> {
    let cab = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let total = cab + (largo_nombre + 1) * 2;
    let mut buf = vec![0u64; total.div_ceil(8)];
    // SAFETY: el búfer es de ceros, está alineado y es más grande que la estructura.
    unsafe {
        let p = buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
        (*p).Wnode.BufferSize = total as u32;
        (*p).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        (*p).Wnode.ClientContext = 1; // marcas de tiempo QPC
        (*p).LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        (*p).LoggerNameOffset = cab as u32;
    }
    buf
}

fn win32(api: &'static str, codigo: u32) -> AppError {
    if codigo == ERROR_ACCESO {
        AppError::NoAdmin
    } else {
        AppError::Win32 { api, codigo }
    }
}

/// Sesión de captura en marcha. Al soltarla se detiene y se libera la sesión ETW.
pub struct Captura {
    compartido: Arc<Compartido>,
    sesion: CONTROLTRACE_HANDLE,
    lectura: PROCESSTRACE_HANDLE,
    hilo: Option<JoinHandle<()>>,
    props: Vec<u64>,
    nombre: Vec<u16>,
}

impl Captura {
    /// Crea la sesión y empieza a recibir los `Present` de todos los procesos.
    pub fn iniciar() -> Res<Captura> {
        limpiar_huerfanas();
        let mut freq = 0i64;
        // SAFETY: puntero a un entero local.
        if unsafe { QueryPerformanceFrequency(&mut freq) } == 0 || freq <= 0 {
            return Err(AppError::Win32 {
                api: "QueryPerformanceFrequency",
                codigo: 0,
            });
        }
        let compartido = Arc::new(Compartido {
            datos: Mutex::new(Datos::default()),
            ms_por_tick: 1000.0 / freq as f64,
        });
        let texto = nombre_sesion();
        let nombre = ancho(&texto);
        let mut props = propiedades(texto.len());
        let mut sesion = CONTROLTRACE_HANDLE { Value: 0 };
        // SAFETY: `props` tiene el tamaño y la alineación que pide la API; `nombre` termina en 0.
        unsafe {
            let p = props.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
            let mut rc = StartTraceW(&mut sesion, nombre.as_ptr(), p);
            if rc == ERROR_YA_EXISTE {
                // Quedó una sesión de una corrida anterior que no se cerró bien.
                let mut vieja = propiedades(texto.len());
                ControlTraceW(
                    CONTROLTRACE_HANDLE { Value: 0 },
                    nombre.as_ptr(),
                    vieja.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
                    EVENT_TRACE_CONTROL_STOP,
                );
                props = propiedades(texto.len());
                rc = StartTraceW(
                    &mut sesion,
                    nombre.as_ptr(),
                    props.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
                );
            }
            if rc != 0 {
                return Err(win32("StartTraceW", rc));
            }
            let rc = EnableTraceEx2(
                sesion,
                &DXGI,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                5,
                0,
                0,
                0,
                null(),
            );
            if rc != 0 {
                detener(sesion, &nombre, &mut props);
                return Err(win32("EnableTraceEx2", rc));
            }
            let mut log: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
            log.LoggerName = nombre.as_ptr() as *mut u16;
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME
                | PROCESS_TRACE_MODE_EVENT_RECORD
                | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
            log.Anonymous2.EventRecordCallback = Some(al_evento);
            log.Context = Arc::as_ptr(&compartido) as *mut _;
            let lectura = OpenTraceW(&mut log);
            if lectura.Value == u64::MAX {
                detener(sesion, &nombre, &mut props);
                return Err(win32("OpenTraceW", 0));
            }
            let valor = lectura.Value;
            let hilo = std::thread::spawn(move || {
                // Bloquea hasta que se detiene la sesión.
                let h = PROCESSTRACE_HANDLE { Value: valor };
                ProcessTrace(&h, 1, null(), null());
            });
            Ok(Captura {
                compartido,
                sesion,
                lectura,
                hilo: Some(hilo),
                props,
                nombre,
            })
        }
    }

    /// Cantidad de eventos recibidos por id de evento, sumando los procesos de `pids`.
    pub fn eventos(&self, pids: &[u32]) -> Vec<(u16, u64)> {
        let mut por_id: HashMap<u16, u64> = HashMap::new();
        if let Ok(d) = self.compartido.datos.lock() {
            for ((pid, id), n) in &d.eventos {
                if pids.contains(pid) {
                    *por_id.entry(*id).or_default() += n;
                }
            }
        }
        let mut v: Vec<_> = por_id.into_iter().collect();
        v.sort_unstable();
        v
    }

    /// Entrega (y vacía) los tiempos entre frames, en ms, acumulados para `pid`.
    pub fn tomar(&self, pid: u32) -> Vec<f64> {
        self.compartido
            .datos
            .lock()
            .ok()
            .and_then(|mut d| d.frames.remove(&pid))
            .unwrap_or_default()
    }

    /// De varios procesos con el mismo nombre (navegadores, Electron), los frames del que
    /// más presentó: es el que dibuja la ventana.
    pub fn tomar_el_mejor(&self, pids: &[u32]) -> Vec<f64> {
        let mut mejor = Vec::new();
        for p in pids {
            let v = self.tomar(*p);
            if v.len() > mejor.len() {
                mejor = v;
            }
        }
        mejor
    }

    /// El proceso con más frames acumulados (sin vaciarlos). Sirve para probar el medidor.
    pub fn mas_activo(&self) -> Option<(u32, usize)> {
        let d = self.compartido.datos.lock().ok()?;
        d.frames
            .iter()
            .map(|(p, v)| (*p, v.len()))
            .max_by_key(|(_, n)| *n)
    }
}

/// Detiene las sesiones `BroukenFPS-Frames-<pid>-<n>` que quedaron de una corrida anterior
/// (el programa se cerró en plena captura). Solo toca las nuestras cuyo proceso ya no existe.
pub fn limpiar_huerfanas() {
    const MAX: usize = 64;
    const NOMBRE_MAX: usize = 1024;
    let cab = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let total = cab + 2 * NOMBRE_MAX * 2;
    let mut buffers: Vec<Vec<u64>> = (0..MAX)
        .map(|_| {
            let mut b = vec![0u64; total.div_ceil(8)];
            // SAFETY: búfer de ceros, alineado y más grande que la estructura.
            unsafe {
                let p = b.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
                (*p).Wnode.BufferSize = total as u32;
                (*p).LoggerNameOffset = cab as u32;
                (*p).LogFileNameOffset = (cab + NOMBRE_MAX * 2) as u32;
            }
            b
        })
        .collect();
    let mut punteros: Vec<*mut EVENT_TRACE_PROPERTIES> = buffers
        .iter_mut()
        .map(|b| b.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES)
        .collect();
    let mut cuenta = 0u32;
    // SAFETY: MAX punteros a búferes válidos con el tamaño que pide la API.
    if unsafe { QueryAllTracesW(punteros.as_mut_ptr(), MAX as u32, &mut cuenta) } != 0 {
        return;
    }
    let vivos: Vec<u32> = processes::listar()
        .unwrap_or_default()
        .iter()
        .map(|p| p.pid)
        .collect();
    for p in punteros.iter().take(cuenta as usize) {
        // SAFETY: la API dejó el nombre (UTF-16, terminado en 0) en LoggerNameOffset.
        let nombre: Vec<u16> = unsafe {
            let base = (*p as *const u8).add((**p).LoggerNameOffset as usize) as *const u16;
            (0..NOMBRE_MAX)
                .map(|i| *base.add(i))
                .take_while(|c| *c != 0)
                .collect()
        };
        let texto = String::from_utf16_lossy(&nombre);
        let Some(resto) = texto.strip_prefix("BroukenFPS-Frames-") else {
            continue;
        };
        let Some(pid) = resto.split('-').next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == std::process::id() || vivos.contains(&pid) {
            continue;
        }
        let mut con_cero = nombre.clone();
        con_cero.push(0);
        // SAFETY: mismos búferes que devolvió QueryAllTracesW.
        unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE { Value: 0 },
                con_cero.as_ptr(),
                *p,
                EVENT_TRACE_CONTROL_STOP,
            );
        }
    }
}

/// Detiene la sesión por nombre (ignora errores: ya puede no existir).
fn detener(sesion: CONTROLTRACE_HANDLE, nombre: &[u16], props: &mut [u64]) {
    // SAFETY: mismos búfer que se usaron para crear la sesión.
    unsafe {
        ControlTraceW(
            sesion,
            nombre.as_ptr(),
            props.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

impl Drop for Captura {
    fn drop(&mut self) {
        detener(self.sesion, &self.nombre, &mut self.props);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
        // SAFETY: el hilo ya terminó; `lectura` es el handle que devolvió OpenTraceW.
        unsafe { CloseTrace(self.lectura) };
    }
}

/// PIDs de todos los procesos con ese nombre de imagen.
pub fn pids_de(nombre: &str) -> Vec<u32> {
    processes::listar()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.nombre.eq_ignore_ascii_case(nombre))
        .map(|p| p.pid)
        .collect()
}

/// PID del primer proceso con ese nombre de imagen.
pub fn pid_de(nombre: &str) -> Option<u32> {
    pids_de(nombre).first().copied()
}

/// Captura `segundos` de frames del proceso `nombre` y devuelve sus tiempos entre frames.
/// Si el proceso no está abierto, es un error (no se inventan datos).
pub fn capturar_proceso(nombre: &str, segundos: u32) -> Res<Vec<f64>> {
    let pids = pids_de(nombre);
    if pids.is_empty() {
        return Err(AppError::Otro(format!(
            "{nombre} no está abierto: no hay frames que medir."
        )));
    }
    let c = Captura::iniciar()?;
    let fin = Instant::now() + Duration::from_secs(segundos as u64);
    while Instant::now() < fin {
        std::thread::sleep(Duration::from_millis(100));
    }
    let frames = c.tomar_el_mejor(&pids);
    if frames.is_empty() {
        return Err(AppError::Otro(format!(
            "{nombre} no presentó frames durante la captura (¿estaba en el menú o minimizado?)."
        )));
    }
    Ok(frames)
}

/// Captura continua: cada `cada`, entrega los frames nuevos de `pids` a `f`, hasta que `f`
/// devuelva `false`. Sirve para medir en vivo desde la consola.
pub fn en_vivo(pids: &[u32], cada: Duration, mut f: impl FnMut(Vec<f64>) -> bool) -> Res<()> {
    let c = Captura::iniciar()?;
    loop {
        std::thread::sleep(cada);
        if !f(c.tomar_el_mejor(pids)) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_tiempo_entre_frames_sale_de_present_consecutivos() {
        let mut d = Datos::default();
        // 10 000 ticks por ms: frames de 16,5 ms y uno de 33 ms.
        for t in [0i64, 165_000, 330_000, 660_000] {
            d.present(7, t, 0.0001);
        }
        assert_eq!(d.frames[&7], vec![16.5, 16.5, 33.0]);
        assert!(!d.frames.contains_key(&8));
    }

    #[test]
    fn una_pausa_larga_no_cuenta_como_frame() {
        let mut d = Datos::default();
        d.present(1, 0, 0.0001);
        d.present(1, 50_000_000, 0.0001); // 5 s
        d.present(1, 50_100_000, 0.0001); // 10 ms
        assert_eq!(d.frames[&1], vec![10.0]);
    }

    /// Necesita administrador y una ventana presentando (el escritorio siempre lo hace):
    /// `cargo test -p brouken-core medidor_real -- --ignored`.
    #[test]
    #[ignore]
    fn medidor_real_ve_al_escritorio() {
        let c = Captura::iniciar().unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let (pid, n) = c.mas_activo().expect("ningún proceso presentó frames");
        let ft = c.tomar(pid);
        println!(
            "pid {pid}: {n} frames, medio {:.1} ms",
            ft.iter().sum::<f64>() / ft.len() as f64
        );
        assert!(n > 20);
    }
}
