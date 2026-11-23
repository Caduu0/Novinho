//! Desenha o ponteiro do mouse num quadro BGRA. A captura de monitor do WebRTC não inclui o ponteiro
//! (a de janela inclui), então, quando a pessoa quer mostrar o mouse na transmissão de tela, ele é
//! desenhado aqui, por cima do quadro, antes de enviar.

/// Compõe o ponteiro atual no quadro `bgra` (BGRA, `stride` bytes por linha). `left`/`top` é a posição
/// do canto do quadro na área de trabalho virtual. Sem ponteiro visível, não faz nada.
pub fn draw(bgra: &mut [u8], w: usize, h: usize, stride: usize, left: i32, top: i32) {
    #[cfg(windows)]
    unsafe {
        draw_windows(bgra, w, h, stride, left, top);
    }
    #[cfg(not(windows))]
    let _ = (bgra, w, h, stride, left, top);
}

#[cfg(windows)]
unsafe fn draw_windows(bgra: &mut [u8], w: usize, h: usize, stride: usize, left: i32, top: i32) {
    use std::ffi::c_void;

    use windows::Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, HGDIOBJ,
        },
        UI::WindowsAndMessaging::{DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, DI_NORMAL, HICON, ICONINFO},
    };

    const SIZE: usize = 64;
    let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    if GetCursorInfo(&mut ci).is_err() || ci.flags.0 & 1 == 0 || ci.hCursor.is_invalid() {
        return;
    }
    let icon = HICON(ci.hCursor.0);
    let mut ii = ICONINFO::default();
    if GetIconInfo(icon, &mut ii).is_err() {
        return;
    }
    let (hx, hy) = (ii.xHotspot as i32, ii.yHotspot as i32);
    if !ii.hbmMask.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
    }
    if !ii.hbmColor.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
    }
    let hdc = CreateCompatibleDC(None);
    if hdc.is_invalid() {
        return;
    }
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE as i32,
        biHeight: -(SIZE as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let Ok(dib) = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(hdc);
        return;
    };
    if bits.is_null() {
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(hdc);
        return;
    }
    let old = SelectObject(hdc, HGDIOBJ(dib.0));
    let canvas = std::slice::from_raw_parts_mut(bits as *mut u8, SIZE * SIZE * 4);
    // O GDI não guarda a transparência do ponteiro: desenha sobre preto e sobre branco e deduz o alfa.
    canvas.fill(0);
    let _ = DrawIconEx(hdc, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);
    let on_black = canvas.to_vec();
    canvas.fill(0xFF);
    let _ = DrawIconEx(hdc, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);
    let on_white = canvas.to_vec();
    SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(dib.0));
    let _ = DeleteDC(hdc);

    let (x0, y0) = (ci.ptScreenPos.x - hx - left, ci.ptScreenPos.y - hy - top);
    for cy in 0..SIZE as i32 {
        let fy = y0 + cy;
        if fy < 0 || fy as usize >= h {
            continue;
        }
        for cx in 0..SIZE as i32 {
            let fx = x0 + cx;
            if fx < 0 || fx as usize >= w {
                continue;
            }
            let i = (cy as usize * SIZE + cx as usize) * 4;
            let diff: i32 = (0..3).map(|k| on_white[i + k] as i32 - on_black[i + k] as i32).sum::<i32>() / 3;
            let alpha = (255 - diff).clamp(0, 255);
            if alpha == 0 {
                continue;
            }
            let o = fy as usize * stride + fx as usize * 4;
            if o + 3 >= bgra.len() {
                continue;
            }
            for k in 0..3 {
                let dst = bgra[o + k] as i32;
                bgra[o + k] = (on_black[i + k] as i32 + dst * (255 - alpha) / 255).clamp(0, 255) as u8;
            }
        }
    }
}
