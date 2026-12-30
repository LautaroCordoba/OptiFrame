//! Procesos: detectar si el juego está abierto (solo listando procesos, sin abrir
//! handles al juego), medir procesos pesados de terceros y bajarles la prioridad.
//! No se toca ningún servicio. Solo se cierran el juego y el launcher al abrir Fortnite
//! (`cerrar_juego_y_launcher`) y los programas que el usuario marcó (`cerrar_elegidos`).
use crate::error::{AppError, Res};
use crate::lista_blanca::{carpeta_conocida, de_ancho};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, BOOL, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetPriorityClass, GetProcessTimes, OpenProcess, SetPriorityClass, TerminateProcess,
    BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

pub const JUEGO: &str = "FortniteClient-Win64-Shipping.exe";
const LAUNCHERS: [&str; 2] = ["EpicGamesLauncher.exe", "FortniteLauncher.exe"];
/// Clase de prioridad que se aplica a los procesos elegidos por el usuario.
pub const PRIORIDAD_BAJA: u32 = BELOW_NORMAL_PRIORITY_CLASS;
/// Un escalón más abajo: solo para lo que trabaja en segundo plano sin apuro.
pub const PRIORIDAD_MINIMA: u32 = IDLE_PRIORITY_CLASS;

/// Tipos de programa conocidos (tabla en `datos/programas.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Llamadas,
    Captura,
    Navegador,
    Musica,
    Mensajeria,
    Launcher,
    Nube,
    Otro,
}

/// Cuánto se le baja la prioridad a un programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nivel {
    /// No se toca: bajarle la prioridad corta el audio o el video.
    NoTocar,
    /// Bajo lo normal.
    Poco,
    /// Mínima: sincroniza o actualiza sin apuro.
    Mucho,
}

const PROGRAMAS: &str = include_str!("../../datos/programas.txt");

/// Tipo de un programa según su nombre de ejecutable.
pub fn tipo(nombre: &str) -> Tipo {
    let n = nombre.to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    PROGRAMAS
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('|'))
        .find(|(prefijo, _)| n.starts_with(prefijo.trim()))
        .map(|(_, t)| match t.trim() {
            "llamadas" => Tipo::Llamadas,
            "captura" => Tipo::Captura,
            "navegador" => Tipo::Navegador,
            "musica" => Tipo::Musica,
            "mensajeria" => Tipo::Mensajeria,
            "launcher" => Tipo::Launcher,
            "nube" => Tipo::Nube,
            _ => Tipo::Otro,
        })
        .unwrap_or(Tipo::Otro)
}

pub fn nivel(t: Tipo) -> Nivel {
    match t {
        Tipo::Llamadas | Tipo::Captura => Nivel::NoTocar,
        Tipo::Nube => Nivel::Mucho,
        _ => Nivel::Poco,
    }
}

/// Clase de prioridad de Windows para un nivel; `None` si no se toca.
pub fn clase(n: Nivel) -> Option<u32> {
    match n {
        Nivel::NoTocar => None,
        Nivel::Poco => Some(PRIORIDAD_BAJA),
        Nivel::Mucho => Some(PRIORIDAD_MINIMA),
    }
}

/// Qué hacer con un programa y, si no se toca, por qué (para mostrarlo en pantalla).
pub fn politica(nombre: &str) -> (Option<u32>, &'static str) {
    match tipo(nombre) {
        Tipo::Llamadas => (None, "es de llamadas: bajarle la prioridad corta el audio"),
        Tipo::Captura => (
            None,
            "graba o transmite: bajarle la prioridad corta la imagen",
        ),
        t => (clase(nivel(t)), ""),
    }
}

/// Nombre de una clase de prioridad, para mostrar.
pub fn nombre_clase(c: u32) -> &'static str {
    match c {
        64 => "Mínima",
        16384 => "Bajo lo normal",
        32 => "Normal",
        32768 => "Sobre lo normal",
        128 => "Alta",
        _ => "Otra",
    }
}

/// Qué programas conviene bajar de la lista de los que más consumen. Se bajan si usan CPU
/// (si no usan CPU, bajarles la prioridad no cambia nada ahora) o si son de los que
/// despiertan en segundo plano (navegadores, launchers, mensajería, sincronización). Las
/// llamadas y las capturas nunca. Devuelve los nombres sin repetir.
pub fn elegir_para_bajar(pesados: &[Pesado]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for p in pesados {
        let t = tipo(&p.nombre);
        let despierta = matches!(
            t,
            Tipo::Navegador | Tipo::Launcher | Tipo::Mensajeria | Tipo::Nube
        );
        if nivel(t) != Nivel::NoTocar
            && (p.cpu_pct >= 1.0 || despierta)
            && !v.iter().any(|n| n.eq_ignore_ascii_case(&p.nombre))
        {
            v.push(p.nombre.clone());
        }
    }
    v
}
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Procesos que nunca se abren ni se modifican: sistema, seguridad, el juego, su
/// anticheat y el launcher. La comparación es por prefijo, sin distinguir mayúsculas.
const INTOCABLES: [&str; 44] = [
    "system",
    "registry",
    "memory compression",
    "[system process]",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "lsaiso",
    "svchost",
    "dwm",
    "explorer",
    "fontdrvhost",
    "audiodg",
    "conhost",
    "ctfmon",
    "sihost",
    "taskhostw",
    "runtimebroker",
    "spoolsv",
    "dllhost",
    "searchhost",
    "startmenuexperiencehost",
    "shellexperiencehost",
    "securityhealth",
    "msmpeng",
    "nissrv",
    "mpdefendercoreservice",
    "smartscreen",
    "wudfhost",
    "nvcontainer",
    "nvdisplay",
    "fortnite",
    "easyanticheat",
    "epicgameslauncher",
    "epicwebhelper",
    "battleye",
    "beservice",
    // Antivirus de terceros conocidos.
    "avp",
    "avastsvc",
    "avgsvc",
    "mbamservice",
];

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub nombre: String,
}

#[derive(Clone, Debug)]
pub struct Pesado {
    pub pid: u32,
    pub nombre: String,
    pub cpu_pct: f64,
    pub ram_mb: u64,
}

struct Manija(HANDLE);
impl Drop for Manija {
    fn drop(&mut self) {
        // SAFETY: handle válido obtenido de la API.
        unsafe { CloseHandle(self.0) };
    }
}

/// Lista de procesos (pid y nombre de imagen). No abre ningún proceso.
pub fn listar() -> Res<Vec<Proc>> {
    // SAFETY: snapshot de solo lectura; PROCESSENTRY32W es un struct plano.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(AppError::Win32 {
                api: "CreateToolhelp32Snapshot",
                codigo: 0,
            });
        }
        let snap = Manija(snap);
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut v = Vec::new();
        let mut sigue = Process32FirstW(snap.0, &mut e);
        while sigue != 0 {
            v.push(Proc {
                pid: e.th32ProcessID,
                nombre: de_ancho(&e.szExeFile),
            });
            sigue = Process32NextW(snap.0, &mut e);
        }
        Ok(v)
    }
}

fn alguno_abierto(nombres: &[&str]) -> Res<bool> {
    Ok(listar()?
        .iter()
        .any(|p| nombres.iter().any(|n| p.nombre.eq_ignore_ascii_case(n))))
}

unsafe extern "system" fn pedir_cierre(h: HWND, l: LPARAM) -> BOOL {
    // SAFETY: `l` apunta al Vec de `cerrar_juego_y_launcher`, vivo durante EnumWindows.
    let pids = &*(l as *const Vec<u32>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if pids.contains(&pid) && IsWindowVisible(h) != 0 {
        PostMessageW(h, WM_CLOSE, 0, 0);
    }
    1
}

fn abiertos(nombres: &[&str]) -> Vec<Proc> {
    listar()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| nombres.iter().any(|n| p.nombre.eq_ignore_ascii_case(n)))
        .collect()
}

fn esperar_cierre(nombres: &[&str], hasta: Duration) -> bool {
    let fin = Instant::now() + hasta;
    while Instant::now() < fin {
        if abiertos(nombres).is_empty() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    abiertos(nombres).is_empty()
}

/// Cierra Fortnite y el launcher de Epic para poder abrirlos de cero. El juego se cierra
/// pidiéndoselo a su ventana (como el botón X): no se abre ningún handle a su proceso. El
/// launcher, que no está protegido, se termina si queda en la bandeja. Devuelve los nombres
/// de lo que siga abierto (vacío si todo se cerró).
pub fn cerrar_juego_y_launcher() -> Vec<String> {
    let juego = abiertos(&[JUEGO]);
    if !juego.is_empty() {
        let pids: Vec<u32> = juego.iter().map(|p| p.pid).collect();
        // SAFETY: el puntero al Vec solo se usa dentro de EnumWindows, que es síncrono.
        unsafe { EnumWindows(Some(pedir_cierre), &pids as *const Vec<u32> as LPARAM) };
        if !esperar_cierre(&[JUEGO], Duration::from_secs(20)) {
            return vec![JUEGO.to_string()];
        }
    }
    // El lanzador de EAC se va solo cuando cierra el juego.
    esperar_cierre(&["FortniteLauncher.exe"], Duration::from_secs(8));
    for p in abiertos(&["EpicGamesLauncher.exe"]) {
        terminar(p.pid);
    }
    esperar_cierre(&LAUNCHERS, Duration::from_secs(5));
    abiertos(&[JUEGO, LAUNCHERS[0], LAUNCHERS[1]])
        .into_iter()
        .map(|p| p.nombre)
        .collect()
}

fn terminar(pid: u32) {
    // SAFETY: handle propio, con el único permiso de terminar el proceso.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 0);
            CloseHandle(h);
        }
    }
}

unsafe extern "system" fn anotar_con_ventana(h: HWND, l: LPARAM) -> BOOL {
    // SAFETY: `l` apunta al Vec de `con_ventana`, vivo durante EnumWindows.
    let pids = &mut *(l as *mut Vec<u32>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if IsWindowVisible(h) != 0 {
        pids.push(pid);
    }
    1
}

/// Nombres (de los dados) que tienen alguna ventana a la vista.
fn con_ventana(nombres: &[&str]) -> Vec<String> {
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: el puntero al Vec solo se usa dentro de EnumWindows, que es síncrono.
    unsafe {
        EnumWindows(
            Some(anotar_con_ventana),
            &mut pids as *mut Vec<u32> as LPARAM,
        )
    };
    nombres
        .iter()
        .filter(|n| abiertos(&[n]).iter().any(|p| pids.contains(&p.pid)))
        .map(|n| n.to_string())
        .collect()
}

/// Cierra los programas que el usuario marcó. Primero se lo pide a sus ventanas (como el
/// botón X). Si alguno sigue con una ventana a la vista (por ejemplo preguntando si guardar)
/// se lo deja abierto entero; lo que quede solo en segundo plano se termina. Devuelve
/// `(cerrados, siguen abiertos)`.
pub fn cerrar_elegidos(nombres: &[String]) -> (Vec<String>, Vec<String>) {
    // Los intocables no se cierran aunque alguien los escriba en la configuración.
    let elegidos: Vec<&str> = nombres
        .iter()
        .map(String::as_str)
        .filter(|n| !intocable(n) && !abiertos(&[n]).is_empty())
        .collect();
    if elegidos.is_empty() {
        return Default::default();
    }
    let pids: Vec<u32> = abiertos(&elegidos).iter().map(|p| p.pid).collect();
    // SAFETY: el puntero al Vec solo se usa dentro de EnumWindows, que es síncrono.
    unsafe { EnumWindows(Some(pedir_cierre), &pids as *const Vec<u32> as LPARAM) };
    let fin = Instant::now() + Duration::from_secs(8);
    while Instant::now() < fin && !con_ventana(&elegidos).is_empty() {
        std::thread::sleep(Duration::from_millis(250));
    }
    let ocupados = con_ventana(&elegidos);
    let resto: Vec<&str> = elegidos
        .iter()
        .copied()
        .filter(|n| !ocupados.iter().any(|o| o == n))
        .collect();
    for p in abiertos(&resto) {
        terminar(p.pid);
    }
    esperar_cierre(&resto, Duration::from_secs(5));
    elegidos
        .iter()
        .map(|n| n.to_string())
        .partition(|n| abiertos(&[n]).is_empty())
}

/// Programas abiertos que tiene sentido ofrecer para cerrar, con la memoria que ocupan entre
/// todos sus procesos (MB), de más a menos.
pub fn para_cerrar() -> Vec<(String, u64)> {
    // Partes de Windows o de otros programas: cerrarlas no sirve.
    const AJENOS: [&str; 4] = ["msedgewebview2", "searchapp", "textinputhost", "powershell"];
    let propio = std::process::id();
    let mut v: Vec<(String, u64)> = Vec::new();
    for p in listar().unwrap_or_default() {
        let n = p.nombre.to_lowercase();
        if p.pid == propio
            || intocable(&n)
            || n.starts_with("optiframe")
            || AJENOS.iter().any(|a| n.starts_with(a))
        {
            continue;
        }
        let Some(h) = abrir(p.pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
            continue;
        };
        let mb = ram_mb(&h);
        match v
            .iter_mut()
            .find(|(o, _)| o.eq_ignore_ascii_case(&p.nombre))
        {
            Some((_, total)) => *total += mb,
            None => v.push((p.nombre, mb)),
        }
    }
    v.retain(|(_, mb)| *mb >= 100);
    v.sort_by_key(|p| std::cmp::Reverse(p.1));
    v
}

pub fn juego_abierto() -> Res<bool> {
    alguno_abierto(&[JUEGO])
}

/// El juego o el launcher están abiertos.
pub fn juego_o_launcher_abierto() -> bool {
    juego_abierto().unwrap_or(false) || launcher_abierto().unwrap_or(false)
}

pub fn launcher_abierto() -> Res<bool> {
    alguno_abierto(&LAUNCHERS)
}

pub fn intocable(nombre: &str) -> bool {
    let n = nombre.to_ascii_lowercase();
    INTOCABLES.iter().any(|p| n.starts_with(p))
}

fn abrir(pid: u32, derechos: u32) -> Option<Manija> {
    // SAFETY: OpenProcess devuelve nulo si falla (proceso protegido o terminado).
    let h = unsafe { OpenProcess(derechos, 0, pid) };
    (!h.is_null()).then_some(Manija(h))
}

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// Tiempo de CPU acumulado (kernel + usuario), en unidades de 100 ns.
fn tiempo_cpu(h: &Manija) -> Option<u64> {
    let cero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut s, mut k, mut u) = (cero, cero, cero, cero);
    // SAFETY: cuatro FILETIME válidos.
    let ok = unsafe { GetProcessTimes(h.0, &mut c, &mut s, &mut k, &mut u) };
    (ok != 0).then(|| ticks(k) + ticks(u))
}

fn ram_mb(h: &Manija) -> u64 {
    // SAFETY: struct plano con su tamaño.
    unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(h.0, &mut m, m.cb) == 0 {
            return 0;
        }
        m.WorkingSetSize as u64 / (1024 * 1024)
    }
}

/// Procesos de terceros que usan CPU o mucha memoria, medidos durante `muestra`.
/// Los intocables y los que no se pueden abrir quedan fuera.
pub fn pesados(muestra: Duration) -> Res<Vec<Pesado>> {
    let propio = std::process::id();
    let hilos = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1) as f64;
    let abiertos: Vec<(Proc, Manija, u64)> = listar()?
        .into_iter()
        .filter(|p| p.pid != propio && p.pid != 0 && !intocable(&p.nombre))
        .filter_map(|p| {
            let h = abrir(p.pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
            let t = tiempo_cpu(&h)?;
            Some((p, h, t))
        })
        .collect();
    let inicio = Instant::now();
    std::thread::sleep(muestra);
    let transcurrido = inicio.elapsed().as_secs_f64() * 1e7; // en unidades de 100 ns
    let mut v: Vec<Pesado> = abiertos
        .into_iter()
        .filter_map(|(p, h, antes)| {
            let cpu = tiempo_cpu(&h)?.saturating_sub(antes) as f64 / (transcurrido * hilos) * 100.0;
            Some(Pesado {
                pid: p.pid,
                nombre: p.nombre,
                cpu_pct: cpu,
                ram_mb: ram_mb(&h),
            })
        })
        .filter(|p| p.cpu_pct >= 1.0 || p.ram_mb >= 300)
        .collect();
    v.sort_by(|a, b| {
        b.cpu_pct
            .total_cmp(&a.cpu_pct)
            .then(b.ram_mb.cmp(&a.ram_mb))
    });
    Ok(v)
}

/// El pid sigue siendo el mismo programa (evita tocar un pid reutilizado) y no es intocable.
fn vigente(pid: u32, nombre: &str) -> Res<bool> {
    Ok(!intocable(nombre)
        && listar()?
            .iter()
            .any(|p| p.pid == pid && p.nombre.eq_ignore_ascii_case(nombre)))
}

/// Clase de prioridad de un proceso. `None` si terminó o está protegido.
pub fn prioridad(pid: u32, nombre: &str) -> Res<Option<u32>> {
    if !vigente(pid, nombre)? {
        return Ok(None);
    }
    let Some(h) = abrir(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return Ok(None);
    };
    // SAFETY: handle válido.
    let clase = unsafe { GetPriorityClass(h.0) };
    Ok((clase != 0).then_some(clase))
}

pub fn fijar_prioridad(pid: u32, nombre: &str, clase: u32) -> Res<()> {
    if !vigente(pid, nombre)? {
        return Err(AppError::NoPermitido(format!("proceso {nombre}")));
    }
    let h = abrir(pid, PROCESS_SET_INFORMATION).ok_or(AppError::Otro(format!(
        "no se pudo abrir {nombre} (protegido o terminado)"
    )))?;
    // SAFETY: handle válido con PROCESS_SET_INFORMATION.
    if unsafe { SetPriorityClass(h.0, clase) } == 0 {
        return Err(AppError::Win32 {
            api: "SetPriorityClass",
            codigo: 0,
        });
    }
    Ok(())
}

/// Nombres que pueden aparecer en registros e informes. Cualquier otro se escribe "otro".
pub fn nombre_publicable(nombre: &str) -> &'static str {
    const CONOCIDOS: [&str; 12] = [
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "opera.exe",
        "brave.exe",
        "discord.exe",
        "spotify.exe",
        "steam.exe",
        "obs64.exe",
        "teams.exe",
        "onedrive.exe",
        "wallpaper64.exe",
    ];
    CONOCIDOS
        .iter()
        .find(|c| c.eq_ignore_ascii_case(nombre))
        .copied()
        .unwrap_or("otro")
}

/// Ejecuta un programa sin ventana y espera como mucho `limite`. Devuelve el código de
/// salida (`None` si hubo que matarlo por tiempo) y su salida estándar.
pub fn ejecutar(programa: &str, args: &[&str], limite: Duration) -> Res<(Option<i32>, String)> {
    ejecutar_en(None, programa, args, limite)
}

/// Ruta completa de un programa de Windows. Llamado solo por el nombre, Windows busca antes
/// junto al .exe, y un archivo puesto ahí correría como administrador.
pub fn ruta_de_sistema(programa: &str) -> Res<std::path::PathBuf> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_System, FOLDERID_Windows};
    if std::path::Path::new(programa).is_absolute() {
        return Ok(programa.into());
    }
    Ok(match programa {
        "explorer.exe" => carpeta_conocida(&FOLDERID_Windows)?.join(programa),
        "powershell.exe" => carpeta_conocida(&FOLDERID_System)?
            .join(r"WindowsPowerShell\v1.0")
            .join(programa),
        _ => carpeta_conocida(&FOLDERID_System)?.join(programa),
    })
}

/// Igual que `ejecutar`, con carpeta de trabajo opcional.
pub fn ejecutar_en(
    carpeta: Option<&std::path::Path>,
    programa: &str,
    args: &[&str],
    limite: Duration,
) -> Res<(Option<i32>, String)> {
    let mut orden = Command::new(ruta_de_sistema(programa)?);
    if let Some(c) = carpeta {
        orden.current_dir(c);
    }
    let mut hijo = orden
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(AppError::io(format!("ejecutar {programa}")))?;
    // Las tuberías se leen en hilos aparte para que el hijo no se bloquee al llenarlas.
    let leer = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let salida = hijo.stdout.take().map(|s| leer(Box::new(s)));
    let errores = hijo.stderr.take().map(|s| leer(Box::new(s)));
    let inicio = Instant::now();
    let codigo = loop {
        match hijo
            .try_wait()
            .map_err(AppError::io(format!("esperar a {programa}")))?
        {
            Some(estado) => break estado.code(),
            None if inicio.elapsed() >= limite => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let mut texto = salida.and_then(|h| h.join().ok()).unwrap_or_default();
    texto.push_str(&errores.and_then(|h| h.join().ok()).unwrap_or_default());
    Ok((codigo, texto.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cierra_solo_lo_elegido_y_nunca_lo_intocable() {
        let exe =
            std::env::temp_dir().join(format!("optiframe-test-{}-cerrar.exe", std::process::id()));
        std::fs::copy(ruta_de_sistema("ping.exe").unwrap(), &exe).unwrap();
        let mut hijo = Command::new(&exe)
            .args(["-n", "60", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let nombre = exe.file_name().unwrap().to_string_lossy().to_string();
        let (cerrados, quedan) = cerrar_elegidos(&["explorer.exe".into(), nombre.clone()]);
        let _ = hijo.kill();
        let _ = hijo.wait();
        let _ = std::fs::remove_file(&exe);
        assert_eq!((cerrados, quedan), (vec![nombre], vec![]));
    }

    #[test]
    fn el_juego_y_la_seguridad_son_intocables() {
        for n in [
            JUEGO,
            "EasyAntiCheat_EOS.exe",
            "MsMpEng.exe",
            "svchost.exe",
            "csrss.exe",
            "EpicGamesLauncher.exe",
        ] {
            assert!(intocable(n), "{n}");
        }
        assert!(!intocable("chrome.exe"));
        assert!(fijar_prioridad(1, JUEGO, PRIORIDAD_BAJA).is_err());
    }

    #[test]
    fn llamadas_y_capturas_no_se_tocan() {
        for n in [
            "Discord.exe",
            "ms-teams.exe",
            "Zoom.exe",
            "TeamViewer.exe",
            "obs64.exe",
        ] {
            assert_eq!(politica(n).0, None, "{n}");
            assert!(!politica(n).1.is_empty(), "{n} debe explicar por qué");
        }
    }

    #[test]
    fn el_resto_baja_segun_su_tipo() {
        // Un escalón para navegadores, launchers y desconocidos...
        for n in [
            "chrome.exe",
            "Spotify.exe",
            "steamwebhelper.exe",
            "algo-desconocido.exe",
        ] {
            assert_eq!(politica(n), (Some(PRIORIDAD_BAJA), ""), "{n}");
        }
        // ...y mínima para lo que sincroniza en segundo plano.
        assert_eq!(politica("OneDrive.exe").0, Some(PRIORIDAD_MINIMA));
        assert_eq!(tipo("DISCORDPTB.EXE"), Tipo::Llamadas);
        assert_eq!(nombre_clase(PRIORIDAD_MINIMA), "Mínima");
    }

    fn pesado(nombre: &str, cpu: f64, ram: u64) -> Pesado {
        Pesado {
            pid: 1,
            nombre: nombre.into(),
            cpu_pct: cpu,
            ram_mb: ram,
        }
    }

    #[test]
    fn elige_a_quien_bajar_con_criterio() {
        let v = elegir_para_bajar(&[
            pesado("Discord.exe", 8.0, 700),  // llamadas: nunca
            pesado("brave.exe", 0.0, 900),    // navegador: despierta aunque ahora esté quieto
            pesado("Brave.exe", 2.0, 500),    // repetido: una sola vez
            pesado("editor.exe", 0.2, 800),   // otro y sin CPU: no cambia nada
            pesado("render.exe", 35.0, 1200), // otro con CPU: sí
            pesado("obs64.exe", 20.0, 400),   // captura: nunca
        ]);
        assert_eq!(v, ["brave.exe", "render.exe"]);
    }

    #[test]
    fn solo_nombres_de_la_lista_cerrada_se_publican() {
        assert_eq!(nombre_publicable("Chrome.exe"), "chrome.exe");
        assert_eq!(nombre_publicable("mi-programa-privado.exe"), "otro");
    }

    #[test]
    fn listar_incluye_al_proceso_propio() {
        let propio = std::process::id();
        assert!(listar().unwrap().iter().any(|p| p.pid == propio));
    }

    #[test]
    fn las_herramientas_de_windows_van_con_ruta_completa() {
        for p in ["powershell.exe", "schtasks.exe", "explorer.exe"] {
            let ruta = ruta_de_sistema(p).unwrap();
            assert!(ruta.is_absolute() && ruta.is_file(), "{}", ruta.display());
        }
    }

    #[test]
    fn ejecutar_respeta_el_limite() {
        let (codigo, salida) =
            ejecutar("cmd.exe", &["/c", "echo hola"], Duration::from_secs(10)).unwrap();
        assert_eq!((codigo, salida.as_str()), (Some(0), "hola"));
        let (codigo, _) = ejecutar(
            "ping.exe",
            &["-n", "30", "127.0.0.1"],
            Duration::from_millis(200),
        )
        .unwrap();
        assert_eq!(codigo, None);
    }
}
