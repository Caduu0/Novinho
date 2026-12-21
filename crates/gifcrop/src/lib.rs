//! Recorta e reduz um GIF animado, mantendo os quadros e o tempo de cada um.
//! O mesmo código roda no app de PC e no site.

use gif::{ColorOutput, DecodeOptions, Decoder, DisposalMethod, Encoder, Frame, Repeat};

/// Maior arquivo de origem aceito: o recorte diminui o GIF, mas ler um arquivo enorme travaria a tela.
pub const SOURCE_MAX: usize = 40 * 1024 * 1024;

/// Parte da imagem original que vai aparecer, em pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

type Reader<'a> = Decoder<&'a [u8]>;

fn open(bytes: &[u8]) -> Result<Reader<'_>, String> {
    let mut o = DecodeOptions::new();
    o.set_color_output(ColorOutput::RGBA);
    o.read_info(bytes).map_err(|_| "Não consegui abrir esse GIF.".to_string())
}

/// Recorta `area` do GIF. Tenta os tamanhos de saída na ordem (do maior para o menor) até caber em
/// `max_bytes`; nunca amplia. Se a área for a imagem inteira e o arquivo já couber, devolve o original.
pub fn crop(bytes: &[u8], area: Area, sizes: &[(u32, u32)], max_bytes: usize) -> Result<Vec<u8>, String> {
    if bytes.len() > SOURCE_MAX {
        return Err(format!("GIF grande demais: o máximo é {} MB.", SOURCE_MAX / (1024 * 1024)));
    }
    let (sw, sh) = {
        let d = open(bytes)?;
        (d.width() as f64, d.height() as f64)
    };
    if sw < 1.0 || sh < 1.0 {
        return Err("Não consegui abrir esse GIF.".into());
    }
    let w = area.w.clamp(1.0, sw);
    let h = area.h.clamp(1.0, sh);
    let a = Area { x: area.x.clamp(0.0, sw - w), y: area.y.clamp(0.0, sh - h), w, h };
    if a.w > sw - 1.0 && a.h > sh - 1.0 && bytes.len() <= max_bytes {
        return Ok(bytes.to_vec());
    }
    let mut last = (0, 0);
    for &(tw, th) in sizes {
        let k = (a.w / tw as f64).min(a.h / th as f64).min(1.0);
        let size = (((tw as f64 * k).round() as u32).max(1), ((th as f64 * k).round() as u32).max(1));
        if size == last {
            continue;
        }
        last = size;
        let out = match render(bytes, a, size, max_bytes, false)? {
            Made::NeedsAlpha => render(bytes, a, size, max_bytes, true)?,
            other => other,
        };
        if let Made::Done(v) = out {
            return Ok(v);
        }
    }
    Err("GIF grande demais, mesmo depois do ajuste. Use um GIF mais curto.".into())
}

enum Made {
    Done(Vec<u8>),
    TooBig,
    /// Tem partes transparentes: os quadros não podem ser guardados só pelas diferenças.
    NeedsAlpha,
}

fn render(bytes: &[u8], a: Area, (tw, th): (u32, u32), max: usize, alpha: bool) -> Result<Made, String> {
    let bad = |_| "Não consegui ler esse GIF.".to_string();
    let mut dec = open(bytes)?;
    let (sw, sh) = (dec.width() as usize, dec.height() as usize);
    let mut canvas = vec![0u8; sw * sh * 4];
    let (cols, rows) = (spans(a.x, a.w, tw, sw), spans(a.y, a.h, th, sh));
    // última cor desenhada em cada ponto: o que não mudou fica transparente e o arquivo diminui
    let mut shown: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, tw as u16, th as u16, &[]).map_err(|e| e.to_string())?;
    enc.set_repeat(Repeat::Infinite).map_err(|e| e.to_string())?;
    let mut any = false;
    // arquivo cortado no fim: aproveita os quadros que deu para ler
    while let Some(f) = match dec.read_next_frame() {
        Ok(f) => f,
        Err(e) if !any => return Err(bad(e)),
        Err(_) => None,
    } {
        any = true;
        let rect = Rect::of(f, sw, sh);
        let before = (f.dispose == DisposalMethod::Previous).then(|| canvas.clone());
        draw(&mut canvas, sw, f, &rect);
        let (dispose, delay) = (f.dispose, f.delay);
        let mut img = scale(&canvas, sw, &cols, &rows);
        if !alpha {
            if img.chunks_exact(4).any(|p| p[3] == 0) {
                return Ok(Made::NeedsAlpha);
            }
            if shown.is_empty() {
                shown = img.clone();
            } else {
                for (p, s) in img.chunks_exact_mut(4).zip(shown.chunks_exact_mut(4)) {
                    if (0..3).all(|i| p[i].abs_diff(s[i]) <= 2) {
                        p.copy_from_slice(&[0, 0, 0, 0]);
                    } else {
                        s.copy_from_slice(p);
                    }
                }
            }
        }
        let mut g = Frame::from_rgba_speed(tw as u16, th as u16, &mut img, 10);
        g.delay = delay;
        g.dispose = if alpha { DisposalMethod::Background } else { DisposalMethod::Keep };
        enc.write_frame(&g).map_err(|e| e.to_string())?;
        if enc.get_ref().len() > max {
            return Ok(Made::TooBig);
        }
        match dispose {
            DisposalMethod::Background => rect.clear(&mut canvas, sw),
            DisposalMethod::Previous => canvas = before.unwrap_or(canvas),
            _ => {}
        }
    }
    if !any {
        return Err("Não consegui ler esse GIF.".into());
    }
    drop(enc);
    Ok(if out.len() > max { Made::TooBig } else { Made::Done(out) })
}

/// Pedaço da tela que um quadro ocupa (cortado na borda).
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Rect {
    fn of(f: &Frame, sw: usize, sh: usize) -> Rect {
        let (x, y) = ((f.left as usize).min(sw), (f.top as usize).min(sh));
        Rect { x, y, w: (f.width as usize).min(sw - x), h: (f.height as usize).min(sh - y) }
    }
    fn clear(&self, canvas: &mut [u8], sw: usize) {
        for y in self.y..self.y + self.h {
            canvas[(y * sw + self.x) * 4..(y * sw + self.x + self.w) * 4].fill(0);
        }
    }
}

fn draw(canvas: &mut [u8], sw: usize, f: &Frame, r: &Rect) {
    for y in 0..r.h {
        for x in 0..r.w {
            let s = (y * f.width as usize + x) * 4;
            let Some(p) = f.buffer.get(s..s + 4) else { return };
            if p[3] != 0 {
                let d = ((r.y + y) * sw + r.x + x) * 4;
                canvas[d..d + 4].copy_from_slice(p);
            }
        }
    }
}

/// Para cada ponto da saída, quais pontos da origem entram na média e com que peso.
fn spans(start: f64, len: f64, out: u32, limit: usize) -> Vec<Vec<(usize, f32)>> {
    let step = len / out as f64;
    (0..out)
        .map(|i| {
            let (a, b) = (start + i as f64 * step, start + (i + 1) as f64 * step);
            let mut v: Vec<(usize, f32)> = (a.floor() as usize..(b.ceil() as usize).min(limit))
                .map(|p| (p, ((p as f64 + 1.0).min(b) - (p as f64).max(a)) as f32))
                .filter(|x| x.1 > 0.0001)
                .collect();
            if v.is_empty() {
                v.push(((a as usize).min(limit - 1), 1.0));
            }
            v
        })
        .collect()
}

fn scale(src: &[u8], sw: usize, cols: &[Vec<(usize, f32)>], rows: &[Vec<(usize, f32)>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cols.len() * rows.len() * 4);
    for r in rows {
        for c in cols {
            let (mut rgb, mut on, mut total) = ([0f32; 3], 0f32, 0f32);
            for &(y, wy) in r {
                for &(x, wx) in c {
                    let i = (y * sw + x) * 4;
                    let k = wx * wy;
                    total += k;
                    if src[i + 3] != 0 {
                        on += k;
                        for (o, s) in rgb.iter_mut().zip(&src[i..i + 3]) {
                            *o += *s as f32 * k;
                        }
                    }
                }
            }
            // GIF não tem meia transparência: o ponto é cheio ou vazio
            if on * 2.0 >= total && on > 0.0 {
                out.extend(rgb.map(|v| (v / on).round().clamp(0.0, 255.0) as u8));
                out.push(255);
            } else {
                out.extend([0, 0, 0, 0]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const NONE: [u8; 4] = [0, 0, 0, 0];

    type Paint = fn(u32, u32) -> [u8; 4];

    fn make(w: u16, h: u16, frames: &[(Paint, u16, DisposalMethod)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = Encoder::new(&mut out, w, h, &[]).unwrap();
        for (paint, delay, dispose) in frames {
            let mut px: Vec<u8> = (0..h as u32).flat_map(|y| (0..w as u32).flat_map(move |x| paint(x, y))).collect();
            let mut f = Frame::from_rgba_speed(w, h, &mut px, 1);
            f.delay = *delay;
            f.dispose = *dispose;
            e.write_frame(&f).unwrap();
        }
        drop(e);
        out
    }

    /// O que aparece na tela em cada quadro: (cor do ponto pedido, tempo).
    fn seen(gif: &[u8], x: usize, y: usize) -> Vec<([u8; 4], u16)> {
        let mut d = open(gif).unwrap();
        let (w, h) = (d.width() as usize, d.height() as usize);
        let mut canvas = vec![0; w * h * 4];
        let mut v = Vec::new();
        while let Some(f) = d.read_next_frame().unwrap() {
            let r = Rect::of(f, w, h);
            draw(&mut canvas, w, f, &r);
            let i = (y * w + x) * 4;
            v.push((canvas[i..i + 4].try_into().unwrap(), f.delay));
            if f.dispose == DisposalMethod::Background {
                r.clear(&mut canvas, w);
            }
        }
        v
    }

    const KEEP: DisposalMethod = DisposalMethod::Keep;

    #[test]
    fn recorta_a_parte_pedida_e_mantem_a_animacao() {
        // esquerda vermelha parada; direita troca de azul para verde
        let g = make(80, 40, &[(|x, _| if x < 40 { RED } else { BLUE }, 7, KEEP), (|x, _| if x < 40 { RED } else { GREEN }, 12, KEEP)]);
        let right = crop(&g, Area { x: 40.0, y: 0.0, w: 40.0, h: 40.0 }, &[(20, 20)], 1 << 20).unwrap();
        assert_eq!(seen(&right, 10, 10), [(BLUE, 7), (GREEN, 12)]);
        let left = crop(&g, Area { x: 0.0, y: 0.0, w: 40.0, h: 40.0 }, &[(20, 20)], 1 << 20).unwrap();
        assert_eq!(seen(&left, 10, 10), [(RED, 7), (RED, 12)]);
        assert_eq!(open(&left).unwrap().width(), 20);
    }

    #[test]
    fn nao_amplia_e_area_fora_da_imagem_e_ajustada() {
        let g = make(30, 30, &[(|_, _| RED, 5, KEEP), (|_, _| BLUE, 5, KEEP)]);
        let c = crop(&g, Area { x: 25.0, y: -9.0, w: 10.0, h: 10.0 }, &[(256, 256)], 1 << 20).unwrap();
        let d = open(&c).unwrap();
        assert_eq!((d.width(), d.height()), (10, 10));
        assert_eq!(seen(&c, 9, 9), [(RED, 5), (BLUE, 5)]);
    }

    #[test]
    fn imagem_inteira_volta_igual() {
        let g = make(30, 30, &[(|_, _| RED, 5, KEEP)]);
        assert_eq!(crop(&g, Area { x: 0.0, y: 0.0, w: 30.0, h: 30.0 }, &[(16, 16)], 1 << 20).unwrap(), g);
    }

    #[test]
    fn transparencia_nao_deixa_rastro() {
        let g = make(40, 40, &[(|x, _| if x < 20 { RED } else { NONE }, 5, DisposalMethod::Background), (|x, _| if x < 20 { NONE } else { BLUE }, 5, DisposalMethod::Background)]);
        let c = crop(&g, Area { x: 0.0, y: 0.0, w: 40.0, h: 20.0 }, &[(40, 20)], 1 << 20).unwrap();
        assert_eq!(seen(&c, 5, 5), [(RED, 5), (NONE, 5)]);
        assert_eq!(seen(&c, 35, 5), [(NONE, 5), (BLUE, 5)]);
    }

    #[test]
    fn quadro_que_volta_ao_anterior() {
        let g = make(40, 40, &[(|_, _| RED, 5, KEEP), (|_, _| BLUE, 5, DisposalMethod::Previous), (|x, _| if x < 20 { GREEN } else { NONE }, 5, KEEP)]);
        let c = crop(&g, Area { x: 0.0, y: 0.0, w: 40.0, h: 20.0 }, &[(40, 20)], 1 << 20).unwrap();
        assert_eq!(seen(&c, 35, 5), [(RED, 5), (BLUE, 5), (RED, 5)]);
    }

    #[test]
    fn diminui_ate_caber_ou_avisa() {
        let noise: Paint = |x, y| {
            let n = x.wrapping_mul(2654435761) ^ y.wrapping_mul(40503).rotate_left(x % 13);
            [n as u8, (n >> 8) as u8, (n >> 16) as u8, 255]
        };
        let g = make(200, 200, &[(noise, 5, KEEP)]);
        let a = Area { x: 0.0, y: 0.0, w: 150.0, h: 150.0 };
        let c = crop(&g, a, &[(150, 150), (40, 40)], 6000).unwrap();
        assert!(c.len() <= 6000);
        assert_eq!(open(&c).unwrap().width(), 40);
        assert!(crop(&g, a, &[(150, 150)], 6000).unwrap_err().contains("grande demais"));
    }

    #[test]
    fn arquivo_estragado_da_erro() {
        let a = Area { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        assert!(crop(b"GIF89a", a, &[(8, 8)], 1000).is_err());
        assert!(crop(b"nada", a, &[(8, 8)], 1000).is_err());
    }
}
