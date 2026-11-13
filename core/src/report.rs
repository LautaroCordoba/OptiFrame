//! Informe visual: un HTML autocontenido (SVG en línea, sin JavaScript ni recursos
//! externos). Solo muestra mediciones reales: sin puntajes compuestos, sin animaciones y
//! sin porcentajes que no lleven cantidad de corridas y variación.
use crate::compare::{Comparacion, Condicion, Resumen};
use crate::processes::nombre_publicable;
use crate::session::{Ajuste, Cambio};

#[derive(Clone)]
pub struct FilaCambio {
    pub modulo: String,
    pub ajuste: String,
    pub antes: String,
    pub despues: String,
    pub evidencia: String,
    pub estado: String,
}

/// Arma una fila sin datos personales: de un proceso solo se publica el nombre si está
/// en la lista cerrada, y nunca se incluyen rutas.
pub fn fila(c: &Cambio, antes: Option<&str>, estado: &str) -> FilaCambio {
    let ajuste = match &c.ajuste {
        Ajuste::Proceso { nombre, .. } => format!("Prioridad de {}", nombre_publicable(nombre)),
        _ => c.etiqueta.clone(),
    };
    FilaCambio {
        modulo: c.modulo.texto().to_string(),
        ajuste,
        antes: antes.unwrap_or("(no existía)").to_string(),
        despues: c.valor.clone(),
        evidencia: c.evidencia.texto().to_string(),
        estado: estado.to_string(),
    }
}

pub struct Datos<'a> {
    pub version: &'a str,
    pub fecha: String,
    pub hardware: Vec<(String, String)>,
    pub perfil: String,
    pub etiqueta_perfil: &'a str,
    pub cambios: Vec<FilaCambio>,
    pub comparacion: Option<&'a Comparacion>,
    pub notas: Vec<String>,
}

/// Agrega al registro local una línea JSON con el resultado de una sesión, para el
/// desarrollador. Usa los mismos datos del informe: sin identificadores ni rutas.
pub fn registrar_sesion(d: &Datos, inf: &crate::session::Informe) {
    let j = crate::logger::json_texto;
    let hardware: Vec<String> = d
        .hardware
        .iter()
        .map(|(k, v)| format!("\"{}\":\"{}\"", j(k), j(v)))
        .collect();
    let ajustes: Vec<String> = d
        .cambios
        .iter()
        .map(|c| {
            format!(
                "{{\"modulo\":\"{}\",\"ajuste\":\"{}\",\"resultado\":\"{}\"}}",
                j(&c.modulo),
                j(&c.ajuste),
                j(c.estado.split(':').next().unwrap_or(""))
            )
        })
        .collect();
    let ab = d
        .comparacion
        .map(|c| j(&c.veredicto_texto()))
        .unwrap_or_default();
    crate::logger::registrar_sesion(&format!(
        "{{\"fecha\":\"{}\",\"version\":\"{}\",\"hardware\":{{{}}},\"perfil\":\"{}\",\"etiqueta\":\"{}\",\"ajustes\":[{}],\"restauracion\":{{\"restaurados\":{},\"conservados\":{},\"pendientes\":{}}},\"ab\":\"{ab}\"}}",
        j(&d.fecha),
        j(d.version),
        hardware.join(","),
        j(&d.perfil),
        j(d.etiqueta_perfil),
        ajustes.join(","),
        inf.restaurados.len(),
        inf.conservados.len(),
        inf.pendientes.len()
    ));
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const ANCHO: f64 = 820.0;
const ALTO: f64 = 260.0;
const IZQ: f64 = 56.0;
const ABAJO: f64 = 28.0;
const ARRIBA: f64 = 12.0;

/// Posición vertical de un valor en un eje que SIEMPRE empieza en cero.
fn y(valor: f64, maximo: f64) -> f64 {
    let alto = ALTO - ABAJO - ARRIBA;
    ARRIBA + alto - (valor / maximo).clamp(0.0, 1.0) * alto
}

fn marco(maximo: f64, unidad: &str) -> String {
    let mut s = format!(
        "<svg viewBox=\"0 0 {ANCHO} {ALTO}\" role=\"img\" xmlns=\"http://www.w3.org/2000/svg\">\
         <rect x=\"0\" y=\"0\" width=\"{ANCHO}\" height=\"{ALTO}\" fill=\"#fff\"/>"
    );
    for parte in [0.0, 0.5, 1.0] {
        let v = maximo * parte;
        let py = y(v, maximo);
        s.push_str(&format!(
            "<line x1=\"{IZQ}\" y1=\"{py:.1}\" x2=\"{ANCHO}\" y2=\"{py:.1}\" stroke=\"#ddd\"/>\
             <text x=\"{:.1}\" y=\"{:.1}\" font-size=\"11\" text-anchor=\"end\">{v:.0} {unidad}</text>",
            IZQ - 6.0,
            py + 4.0
        ));
    }
    s
}

/// Reduce la serie a como mucho `n` puntos quedándose con el máximo de cada tramo, para
/// que ningún tirón desaparezca del gráfico.
pub fn reducir(serie: &[f64], n: usize) -> Vec<f64> {
    let tramo = serie.len().div_ceil(n).max(1);
    serie
        .chunks(tramo)
        .map(|c| c.iter().copied().fold(0.0, f64::max))
        .collect()
}

fn linea(serie: &[f64], maximo: f64, estilo: &str) -> String {
    let p = reducir(serie, 400);
    let paso = (ANCHO - IZQ) / (p.len().max(2) - 1) as f64;
    let puntos: Vec<String> = p
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{:.1},{:.1}", IZQ + i as f64 * paso, y(*v, maximo)))
        .collect();
    format!(
        "<polyline fill=\"none\" {estilo} points=\"{}\"/>",
        puntos.join(" ")
    )
}

const TRAZO_BASE: &str = "stroke=\"#6b7280\" stroke-width=\"1.5\" stroke-dasharray=\"5 4\"";
const TRAZO_OPT: &str = "stroke=\"#6d28d9\" stroke-width=\"1.8\"";

/// Tiempo entre frames de ambas sesiones, superpuesto en el mismo eje desde cero.
fn grafico_frametimes(base: &[f64], opt: &[f64]) -> String {
    let maximo = base.iter().chain(opt).copied().fold(1.0, f64::max);
    format!(
        "{}{}{}</svg><p class=\"leyenda\">Línea punteada gris: base. Línea continua violeta: optimizada. \
         Eje vertical desde 0 ms, sin recortes.</p>",
        marco(maximo, "ms"),
        linea(base, maximo, TRAZO_BASE),
        linea(opt, maximo, TRAZO_OPT)
    )
}

fn barras(b: &Resumen, o: &Resumen) -> String {
    let grupos = [
        ("FPS promedio", b.fps.media, o.fps.media),
        ("1 % low", b.low1.media, o.low1.media),
        ("0,1 % low", b.low01.media, o.low01.media),
    ];
    let maximo = grupos.iter().flat_map(|g| [g.1, g.2]).fold(1.0, f64::max) * 1.1;
    let mut s = marco(maximo, "FPS");
    let ancho_grupo = (ANCHO - IZQ) / grupos.len() as f64;
    for (i, (nombre, base, opt)) in grupos.iter().enumerate() {
        let x0 = IZQ + i as f64 * ancho_grupo + ancho_grupo * 0.2;
        let ab = ancho_grupo * 0.28;
        let piso = y(0.0, maximo);
        for (j, (v, relleno)) in [
            (
                base,
                "fill=\"#fff\" stroke=\"#6b7280\" stroke-dasharray=\"5 4\"",
            ),
            (opt, "fill=\"#6d28d9\""),
        ]
        .iter()
        .enumerate()
        {
            let x = x0 + j as f64 * (ab + 6.0);
            let py = y(**v, maximo);
            s.push_str(&format!(
                "<rect x=\"{x:.1}\" y=\"{py:.1}\" width=\"{ab:.1}\" height=\"{:.1}\" {relleno}/>\
                 <text x=\"{:.1}\" y=\"{:.1}\" font-size=\"11\" text-anchor=\"middle\">{v:.1}</text>",
                piso - py,
                x + ab / 2.0,
                py - 3.0
            ));
        }
        s.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"12\" text-anchor=\"middle\">{nombre}</text>",
            x0 + ab + 3.0,
            ALTO - 8.0
        ));
    }
    s.push_str("</svg><p class=\"leyenda\">Barra de borde punteado: base. Barra violeta: optimizada. Eje vertical desde 0 FPS.</p>");
    s
}

fn histograma(base: &[f64], opt: &[f64]) -> String {
    const CAJAS: usize = 24;
    let maximo_ms = base.iter().chain(opt).copied().fold(1.0, f64::max);
    let contar = |serie: &[f64]| {
        let mut c = [0usize; CAJAS];
        for v in serie {
            c[((v / maximo_ms * CAJAS as f64) as usize).min(CAJAS - 1)] += 1;
        }
        // En porcentaje del total, para comparar sesiones de distinta duración.
        c.map(|n| n as f64 * 100.0 / serie.len().max(1) as f64)
    };
    let (hb, ho) = (contar(base), contar(opt));
    let maximo = hb.iter().chain(&ho).copied().fold(1.0, f64::max);
    let mut s = marco(maximo, "%");
    let ancho = (ANCHO - IZQ) / CAJAS as f64;
    let piso = y(0.0, maximo);
    for i in 0..CAJAS {
        let x = IZQ + i as f64 * ancho;
        s.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"none\" stroke=\"#6b7280\" stroke-dasharray=\"3 3\"/>\
             <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"#6d28d9\"/>",
            x + 1.0, y(hb[i], maximo), ancho / 2.0 - 1.0, piso - y(hb[i], maximo),
            x + ancho / 2.0, y(ho[i], maximo), ancho / 2.0 - 1.0, piso - y(ho[i], maximo),
        ));
    }
    s.push_str(&format!(
        "</svg><p class=\"leyenda\">Porcentaje de frames por tiempo entre frames, de 0 a {maximo_ms:.0} ms. \
         Borde punteado: base. Violeta: optimizada.</p>"
    ));
    s
}

fn seccion_comparacion(c: &Comparacion) -> String {
    let mut s = format!(
        "<h2>Comparación antes / después</h2><p class=\"veredicto\">{}</p>",
        esc(&c.veredicto_texto())
    );
    let (Some(b), Some(o)) = (c.resumen(Condicion::Base), c.resumen(Condicion::Optimizada)) else {
        s.push_str("<p>No hay capturas de frames de ambas sesiones, así que no se muestran gráficos ni se informa ninguna mejora.</p>");
        return s;
    };
    s.push_str(&format!(
        "<table><tr><th>Métrica</th><th>Base (media ± desvío, {} corridas)</th><th>Optimizada (media ± desvío, {} corridas)</th></tr>",
        b.n, o.n
    ));
    for (nombre, mb, mo) in [
        ("FPS promedio", b.fps, o.fps),
        ("1 % low (FPS)", b.low1, o.low1),
        ("0,1 % low (FPS)", b.low01, o.low01),
        ("Picos por corrida", b.picos, o.picos),
        ("Uso de CPU del sistema (%)", b.cpu, o.cpu),
    ] {
        s.push_str(&format!(
            "<tr><td>{nombre}</td><td>{:.1} ± {:.1}</td><td>{:.1} ± {:.1}</td></tr>",
            mb.media, mb.desvio, mo.media, mo.desvio
        ));
    }
    s.push_str("</table>");
    // Los gráficos de detalle usan la primera corrida válida de cada condición.
    let serie = |cond| {
        c.validas(cond)
            .first()
            .map(|r| r.frametimes.clone())
            .unwrap_or_default()
    };
    let (fb, fo) = (serie(Condicion::Base), serie(Condicion::Optimizada));
    s.push_str("<h3>Tiempo entre frames</h3>");
    s.push_str(&grafico_frametimes(&fb, &fo));
    s.push_str("<h3>FPS</h3>");
    s.push_str(&barras(&b, &o));
    s.push_str("<h3>Distribución del tiempo entre frames</h3>");
    s.push_str(&histograma(&fb, &fo));
    if c.ciega {
        s.push_str("<h3>Prueba a ciegas</h3><table><tr><th>Corrida</th><th>Condición (revelada)</th><th>Fluidez (1 a 5)</th><th>Respuesta (1 a 5)</th></tr>");
        for (i, r) in c.corridas.iter().enumerate() {
            if let Some((f, resp)) = r.puntaje {
                s.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{f}</td><td>{resp}</td></tr>",
                    i + 1,
                    r.condicion.texto()
                ));
            }
        }
        s.push_str("</table>");
    }
    s
}

pub fn generar(d: &Datos) -> String {
    let mut s = format!(
        "<!DOCTYPE html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Informe de BroukenFPS</title><style>\
         body{{font-family:Segoe UI,Arial,sans-serif;max-width:860px;margin:24px auto;padding:0 16px;color:#111;background:#fff}}\
         table{{border-collapse:collapse;width:100%;margin:8px 0 20px}}td,th{{border-bottom:1px solid #ddd;padding:6px 8px;text-align:left;font-size:14px}}\
         .veredicto{{font-size:17px;font-weight:600}}.leyenda,.pie{{font-size:12px;color:#444}}svg{{width:100%;height:auto}}\
         </style></head><body><h1>Informe de BroukenFPS</h1><p>{} · versión {}</p>",
        esc(&d.fecha),
        esc(d.version)
    );
    s.push_str("<h2>Equipo</h2><table>");
    for (k, v) in &d.hardware {
        s.push_str(&format!("<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(v)));
    }
    s.push_str(&format!(
        "<tr><th>Perfil</th><td>{} ({})</td></tr></table>",
        esc(&d.perfil),
        esc(d.etiqueta_perfil)
    ));

    s.push_str("<h2>Cambios aplicados</h2>");
    if d.cambios.is_empty() {
        s.push_str("<p>No se aplicó ningún cambio.</p>");
    } else {
        s.push_str("<table><tr><th>Módulo</th><th>Ajuste</th><th>Antes</th><th>Durante la sesión</th><th>Evidencia</th><th>Resultado</th></tr>");
        for f in &d.cambios {
            s.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&f.modulo),
                esc(&f.ajuste),
                esc(&f.antes),
                esc(&f.despues),
                esc(&f.evidencia),
                esc(&f.estado)
            ));
        }
        s.push_str("</table>");
    }
    match d.comparacion {
        Some(c) => s.push_str(&seccion_comparacion(c)),
        None => s.push_str("<h2>Comparación antes / después</h2><p>Sin mediciones: no se informa ninguna mejora. Usá \"Comparar antes/después\" para medir.</p>"),
    }
    if !d.notas.is_empty() {
        s.push_str("<h2>Notas</h2><ul>");
        for n in &d.notas {
            s.push_str(&format!("<li>{}</li>", esc(n)));
        }
        s.push_str("</ul>");
    }
    s.push_str(
        "<p class=\"pie\">Definiciones: 1 % low = 1000 / promedio del 1 % de frames más lentos. Pico = frame que tarda más que \
         el múltiplo configurado de la mediana. La primera corrida tras cada cambio se descarta como calentamiento. \
         Proyecto independiente, no afiliado a Epic Games ni a NVIDIA.</p></body></html>",
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::tests::comparacion;
    use crate::hardware::tests::ficha_i3_1050;
    use crate::session::{Evidencia, Modulo};

    fn datos(c: Option<&Comparacion>) -> Datos<'_> {
        let proceso = Cambio {
            modulo: Modulo::Procesos,
            etiqueta: "Prioridad de programa-secreto.exe (pid 77)".into(),
            ajuste: Ajuste::Proceso {
                pid: 77,
                nombre: "programa-secreto.exe".into(),
            },
            valor: "16384".into(),
            evidencia: Evidencia::Debil,
        };
        let ini = Cambio {
            modulo: Modulo::Fortnite,
            etiqueta: "Sombras (0 = desactivadas)".into(),
            ajuste: Ajuste::Ini {
                ruta: r"C:\Users\juan\AppData\Local\x.ini".into(),
                seccion: "S".into(),
                clave: "k".into(),
            },
            valor: "0".into(),
            evidencia: Evidencia::Solida,
        };
        Datos {
            version: "0.1.0",
            fecha: "2026-11-13 10:00:00".into(),
            hardware: ficha_i3_1050().pares(),
            perfil: "Core i3-7100 + GeForce GTX 1050".into(),
            etiqueta_perfil: "VALIDADO",
            cambios: vec![
                fila(&proceso, Some("32"), "aplicado"),
                fila(&ini, Some("3"), "aplicado"),
            ],
            comparacion: c,
            notas: vec!["<nota>".into()],
        }
    }

    #[test]
    fn el_eje_vertical_empieza_en_cero() {
        assert_eq!(y(0.0, 50.0), ALTO - ABAJO);
        assert_eq!(y(50.0, 50.0), ARRIBA);
        assert_eq!(
            y(999.0, 50.0),
            ARRIBA,
            "un valor fuera de rango no se sale del gráfico"
        );
        let c = comparacion(&[(60.0, 40.0); 3], &[(60.0, 20.0); 3]);
        let html = generar(&datos(Some(&c)));
        assert!(html.contains(">0 ms</text>") && html.contains(">0 FPS</text>"));
        assert!(
            html.contains("stroke-dasharray") && html.contains("#6d28d9"),
            "se distinguen por trazo, no solo por color"
        );
    }

    #[test]
    fn reducir_conserva_los_tirones() {
        let mut serie = vec![10.0; 5000];
        serie[1234] = 300.0;
        let r = reducir(&serie, 400);
        assert!(r.len() <= 400 && r.contains(&300.0));
    }

    #[test]
    fn nunca_muestra_mejora_sin_corridas_y_variacion() {
        let c = comparacion(&[(60.0, 40.0); 3], &[(60.0, 20.0); 3]);
        let html = generar(&datos(Some(&c)));
        assert!(
            html.contains("Mejora medida")
                && html.contains("corridas válidas")
                && html.contains('±')
        );

        // Sin base o sin mediciones no aparece ninguna mejora.
        for html in [
            generar(&datos(Some(&comparacion(&[], &[(60.0, 20.0); 3])))),
            generar(&datos(None)),
        ] {
            assert!(!html.contains("Mejora medida") && !html.contains("<svg"));
        }
        let ruidosa = comparacion(
            &[(60.0, 40.0), (60.0, 25.0), (60.0, 50.0)],
            &[(60.0, 30.0), (60.0, 33.0), (60.0, 31.0)],
        );
        assert!(generar(&datos(Some(&ruidosa))).contains("Sin diferencia significativa"));
    }

    #[test]
    fn sin_datos_de_la_lista_de_exclusion() {
        let html = generar(&datos(None));
        assert!(!html.contains("programa-secreto") && html.contains("Prioridad de otro"));
        assert!(!html.contains(r"C:\Users") && !html.contains("juan"));
        if let Ok(usuario) = std::env::var("USERNAME") {
            assert!(!html.to_lowercase().contains(&usuario.to_lowercase()));
        }
        assert!(html.contains("&lt;nota&gt;"), "el texto se escapa");
        assert!(
            !html.contains("<script") && !html.contains("http"),
            "sin JS ni recursos externos"
        );
    }
}
