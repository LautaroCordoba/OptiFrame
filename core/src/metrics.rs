//! Medición: estadísticas de tiempo entre frames y uso del sistema.
//!
//! Definiciones (públicas y reproducibles):
//! - FPS promedio = 1000 × cantidad de frames / suma de los tiempos entre frames (ms).
//! - 1 % low = 1000 / promedio del 1 % de frames más lentos (0,1 % low: ídem con 0,1 %).
//! - Percentil 99 = tiempo entre frames que no supera el 99 % de los frames (rango más cercano).
//! - Pico = frame que tarda más que `múltiplo` × la mediana.
use std::time::Duration;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    pub frames: usize,
    pub fps_prom: f64,
    pub low1: f64,
    pub low01: f64,
    pub p99_ms: f64,
    pub mediana_ms: f64,
    pub picos: usize,
}

/// Estadísticas de una serie de tiempos entre frames (ms). `None` si no hay datos.
pub fn estadisticas(frametimes: &[f64], multiplo_pico: f64) -> Option<Stats> {
    let mut orden: Vec<f64> = frametimes
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    if orden.is_empty() {
        return None;
    }
    orden.sort_by(f64::total_cmp);
    let n = orden.len();
    let percentil = |p: f64| orden[((p * n as f64).ceil() as usize).clamp(1, n) - 1];
    // Promedio del `fraccion` de frames más lentos, expresado en FPS.
    let low = |fraccion: f64| {
        let k = ((n as f64 * fraccion).ceil() as usize).clamp(1, n);
        1000.0 / (orden[n - k..].iter().sum::<f64>() / k as f64)
    };
    let mediana = percentil(0.5);
    Some(Stats {
        frames: n,
        fps_prom: 1000.0 * n as f64 / orden.iter().sum::<f64>(),
        low1: low(0.01),
        low01: low(0.001),
        p99_ms: percentil(0.99),
        mediana_ms: mediana,
        picos: orden
            .iter()
            .filter(|x| **x > mediana * multiplo_pico)
            .count(),
    })
}

// ---------------------------------------------------------------- sistema

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

fn tiempos_sistema() -> Option<(u64, u64)> {
    let cero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut inactivo, mut kernel, mut usuario) = (cero, cero, cero);
    // SAFETY: tres FILETIME válidos.
    let ok = unsafe { GetSystemTimes(&mut inactivo, &mut kernel, &mut usuario) };
    // El tiempo de kernel incluye el inactivo.
    (ok != 0).then(|| (ticks(inactivo), ticks(kernel) + ticks(usuario)))
}

/// Uso de CPU de todo el sistema (0 a 100) durante `durante`.
pub fn uso_cpu(durante: Duration) -> f64 {
    let antes = tiempos_sistema();
    std::thread::sleep(durante);
    match (antes, tiempos_sistema()) {
        (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => {
            (1.0 - (i1 - i0) as f64 / (t1 - t0) as f64).clamp(0.0, 1.0) * 100.0
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_y_picos() {
        // 99 frames de 10 ms y uno de 50 ms.
        let mut ft = vec![10.0; 99];
        ft.push(50.0);
        let s = estadisticas(&ft, 2.5).unwrap();
        assert_eq!(s.frames, 100);
        assert!((s.fps_prom - 1000.0 * 100.0 / 1040.0).abs() < 1e-9);
        assert_eq!(s.low1, 20.0, "el 1 % más lento es el frame de 50 ms");
        assert_eq!(s.low01, 20.0);
        assert_eq!(s.p99_ms, 10.0);
        assert_eq!(s.mediana_ms, 10.0);
        assert_eq!(s.picos, 1);
    }

    #[test]
    fn sin_datos_no_hay_estadisticas() {
        assert_eq!(estadisticas(&[], 2.5), None);
        assert_eq!(estadisticas(&[f64::NAN, -1.0, 0.0], 2.5), None);
    }
}
