//! Arte generado: las manos ASCII animadas y la textura de grano. Todo se calcula acá, con
//! la biblioteca estándar, y es barato: un cuadro son ~4 KB de texto.
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Las manos de "La creación de Adán" en ASCII (200 columnas por 23 filas).
const MANOS: &str = include_str!("manos.txt");
/// De menos a más brillo.
const RAMPA: &[u8] = b" .,:;-~=+*#%@";

fn azar(i: u32, t: u32) -> f32 {
    let mut h = i.wrapping_mul(374_761_393) ^ t.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) as f32) / (u32::MAX as f32)
}

/// Las manos en el cuadro `t`: los dibujos no se mueven, pero cada carácter puede subir o
/// bajar un paso de la rampa (unos pocos al azar y una onda suave que cruza de izquierda a
/// derecha). Con `intensa` la onda es más ancha. Determinista: mismo `t`, mismo texto.
pub fn manos(t: u32, intensa: bool) -> String {
    let umbral = if intensa { 0.6 } else { 0.82 };
    let mut s = String::with_capacity(MANOS.len());
    let (mut col, mut i) = (0u32, 0u32);
    for ch in MANOS.chars() {
        i += 1;
        if ch == '\n' {
            s.push('\n');
            col = 0;
            continue;
        }
        col += 1;
        let Some(k) = RAMPA
            .iter()
            .position(|&r| r as char == ch)
            .filter(|&k| k > 0)
        else {
            s.push(ch);
            continue;
        };
        let n = azar(i, t);
        let onda = (col as f32 * 0.05 - t as f32 * 0.55).sin() > umbral;
        let j = if n < 0.07 {
            k - 1
        } else if n > 0.93 || (onda && n > 0.62) {
            k + 1
        } else {
            k
        };
        s.push(RAMPA[j.clamp(1, RAMPA.len() - 1)] as char);
    }
    s
}

/// Textura de grano de película: puntos blancos de transparencia irregular, para repetir
/// en mosaico sobre toda la ventana. Una sola vez al arrancar; no cambia.
pub fn grano() -> Image {
    const LADO: u32 = 160;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(LADO, LADO);
    // xorshift con semilla fija: el grano es siempre el mismo.
    let mut r: u32 = 0x9E37_79B9;
    for p in buf.make_mut_slice() {
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        // Casi todo transparente; algunos puntos apenas visibles.
        let a = if r & 7 == 0 {
            ((r >> 8) & 0x1F) as u8
        } else {
            0
        };
        *p = Rgba8Pixel {
            r: 255,
            g: 255,
            b: 255,
            a,
        };
    }
    Image::from_rgba8(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_cuadro_conserva_las_medidas_y_es_ascii() {
        let c = manos(7, false);
        assert_eq!(c.lines().count(), MANOS.lines().count());
        for (a, b) in c.lines().zip(MANOS.lines()) {
            assert_eq!(a.chars().count(), b.chars().count());
        }
        assert!(c.is_ascii());
    }

    #[test]
    fn es_determinista_y_los_caracteres_cambian_poco() {
        assert_eq!(manos(3, false), manos(3, false));
        let (a, b) = (manos(3, false), manos(4, false));
        assert_ne!(a, b);
        let con_dibujo = a.bytes().filter(|c| *c != b' ' && *c != b'\n').count();
        // Respecto del dibujo original cambia una minoría, así que se sigue reconociendo.
        let distintos = a.bytes().zip(MANOS.bytes()).filter(|(x, y)| x != y).count();
        assert!(con_dibujo > 500);
        assert!(distintos * 3 < con_dibujo, "{distintos} de {con_dibujo}");
    }

    #[test]
    fn los_espacios_no_se_tocan() {
        let c = manos(11, true);
        for (a, b) in c.chars().zip(MANOS.chars()) {
            if b == ' ' {
                assert_eq!(a, ' ');
            }
        }
    }
}
