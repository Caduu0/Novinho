//! Janela sem borda: arrastar, redimensionar e botões, via winit.
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use slint::winit_030::{winit, WinitWindowAccessor};

use winit::window::ResizeDirection;

pub fn begin_drag(w: &slint::Window) {
    w.with_winit_window(|ww| {
        let _ = ww.drag_window();
    });
}

/// 0=N 1=S 2=E 3=W 4=NE 5=NW 6=SE 7=SW
pub fn begin_resize(w: &slint::Window, edge: i32) {
    let dir = match edge {
        0 => ResizeDirection::North,
        1 => ResizeDirection::South,
        2 => ResizeDirection::East,
        3 => ResizeDirection::West,
        4 => ResizeDirection::NorthEast,
        5 => ResizeDirection::NorthWest,
        6 => ResizeDirection::SouthEast,
        _ => ResizeDirection::SouthWest,
    };
    w.with_winit_window(|ww| {
        let _ = ww.drag_resize_window(dir);
    });
}

fn hwnd_of(w: &slint::Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    w.with_winit_window(|ww| match ww.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(x)) => Some(x.hwnd.get()),
        _ => None,
    })
    .flatten()
}

/// Onde a janela está: (esquerda, topo, direita, base, maximizada). O retângulo é o do tamanho normal,
/// mesmo com a janela maximizada.
pub fn place(w: &slint::Window) -> Option<(i32, i32, i32, i32, bool)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, SW_SHOWMAXIMIZED, WINDOWPLACEMENT};
    let hwnd = hwnd_of(w)?;
    let mut p: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(hwnd as *mut core::ffi::c_void, &mut p) } == 0 {
        return None;
    }
    let r = p.rcNormalPosition;
    Some((r.left, r.top, r.right, r.bottom, p.showCmd == SW_SHOWMAXIMIZED as u32))
}

/// Põe a janela de volta onde estava. Falso se o lugar não existe mais (monitor desligado, tamanho absurdo).
pub fn restore_place(w: &slint::Window, p: (i32, i32, i32, i32, bool)) -> bool {
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL},
        UI::WindowsAndMessaging::{SetWindowPlacement, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, WINDOWPLACEMENT},
    };
    let (l, t, r, b, max) = p;
    if r - l < 600 || b - t < 400 {
        return false;
    }
    let rect = RECT { left: l, top: t, right: r, bottom: b };
    if unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null() {
        return false;
    }
    let Some(hwnd) = hwnd_of(w) else { return false };
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    wp.rcNormalPosition = rect;
    wp.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
    unsafe { SetWindowPlacement(hwnd as *mut core::ffi::c_void, &wp) != 0 }
}

// ---------- bandeja do sistema ----------

const TRAY_MSG: u32 = 0x8000 + 1; // WM_APP + 1
static IN_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ON_TRAY_QUIT: std::sync::OnceLock<Hook> = std::sync::OnceLock::new();
/// Tira o ícone ao encerrar (senão ele fica "fantasma" até o mouse passar por cima).
pub fn remove_tray_icon() {
    tray_icon(false);
}

/// Clique no ícone: volta da bandeja ou, com a janela já aberta, traz para a frente.
pub fn show_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    if restore_from_tray() {
        return;
    }
    let hwnd = MAIN_HWND.load(Ordering::SeqCst) as *mut core::ffi::c_void;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

/// O que fazer com "Sair" do menu do ícone da bandeja.
pub fn on_tray_quit(hook: impl Fn() + Send + Sync + 'static) {
    let _ = ON_TRAY_QUIT.set(Box::new(hook));
}

fn tray_icon(add: bool) {
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW},
            WindowsAndMessaging::{GetSystemMetrics, LoadIconW, LoadImageW, IDI_APPLICATION, IMAGE_ICON, SM_CXSMICON, SM_CYSMICON},
        },
    };
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        return;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd as *mut core::ffi::c_void;
    data.uID = 2;
    if add {
        // no tamanho exato da bandeja: o LoadIconW traz o de 32 e o Windows encolhe, borrado
        data.hIcon = unsafe {
            LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0)
        };
        if data.hIcon.is_null() {
            data.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
        }
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        data.uCallbackMessage = TRAY_MSG;
        copy_wide(&mut data.szTip, "Novinho");
        unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    } else {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    }
}

/// Esconde a janela e deixa só o ícone na bandeja (o app segue rodando).
pub fn hide_to_tray() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd == 0 || IN_TRAY.swap(true, Ordering::SeqCst) {
        return;
    }
    unsafe { ShowWindow(hwnd as *mut core::ffi::c_void, SW_HIDE) };
}

/// Traz a janela de volta da bandeja. Falso se ela não estava lá.
pub fn restore_from_tray() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsZoomed, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
    let hwnd = MAIN_HWND.load(Ordering::SeqCst) as *mut core::ffi::c_void;
    if !IN_TRAY.swap(false, Ordering::SeqCst) {
        return false;
    }
    unsafe {
        ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_SHOW } else { SW_RESTORE });
        SetForegroundWindow(hwnd);
    }
    true
}

fn tray_menu(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow, TrackPopupMenu, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON},
    };
    unsafe {
        let menu = CreatePopupMenu();
        let open: Vec<u16> = "Abrir o Novinho\0".encode_utf16().collect();
        let quit: Vec<u16> = "Sair\0".encode_utf16().collect();
        AppendMenuW(menu, MF_STRING, 1, open.as_ptr());
        AppendMenuW(menu, MF_STRING, 2, quit.as_ptr());
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // sem isto o menu não fecha ao clicar fora
        SetForegroundWindow(hwnd);
        let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, std::ptr::null());
        DestroyMenu(menu);
        match pick {
            1 => show_window(),
            2 => {
                if let Some(hook) = ON_TRAY_QUIT.get() {
                    hook();
                }
            }
            _ => {}
        }
    }
}

type Hook = Box<dyn Fn() + Send + Sync>;
static ON_SESSION_END: std::sync::OnceLock<Hook> = std::sync::OnceLock::new();

/// O que fazer quando o Windows está desligando, reiniciando ou saindo da conta (o programa é
/// encerrado sem passar pelo X).
pub fn on_session_end(hook: impl Fn() + Send + Sync + 'static) {
    let _ = ON_SESSION_END.set(Box::new(hook));
}

fn watch_session_end(hwnd: isize) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::WM_ENDSESSION,
        },
    };
    unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
        if msg == TRAY_MSG {
            // clique (soltar) ou duplo clique com o esquerdo abre; o direito mostra o menu
            match (l & 0xffff) as u32 {
                0x202 | 0x203 => show_window(),
                0x205 => tray_menu(h),
                _ => {}
            }
            return 0;
        }
        // wParam diferente de zero: a sessão vai mesmo terminar (não foi cancelada)
        if msg == WM_ENDSESSION && w != 0 {
            if let Some(hook) = ON_SESSION_END.get() {
                hook();
            }
        }
        unsafe { DefSubclassProc(h, msg, w, l) }
    }
    unsafe { SetWindowSubclass(hwnd as HWND, Some(proc), 1, 0) };
    // o ícone fica na bandeja enquanto o app estiver rodando
    tray_icon(true);
}

/// Cantos arredondados (estilo Windows 11) na janela sem borda. Só vale depois da janela aparecer.
pub fn round_corners(w: &slint::Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    w.with_winit_window(|ww| {
        if let Ok(h) = ww.window_handle() {
            if let RawWindowHandle::Win32(x) = h.as_raw() {
                MAIN_HWND.store(x.hwnd.get(), Ordering::SeqCst);
                watch_session_end(x.hwnd.get());

                // DWMWA_WINDOW_CORNER_PREFERENCE (33) = DWMWCP_ROUND (2)
                let pref: i32 = 2;
                unsafe {
                    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                        x.hwnd.get() as *mut core::ffi::c_void,
                        33,
                        &pref as *const i32 as *const core::ffi::c_void,
                        4,
                    );
                }
            }
        }
    });
}

/// A janela da frente é deste app?
pub fn app_in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid == std::process::id()
}

/// A janela principal do Novinho está na frente? (janelas do Windows, como "Abrir arquivo", não contam)
pub fn main_in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let h = MAIN_HWND.load(Ordering::SeqCst);
    h != 0 && unsafe { GetForegroundWindow() } as isize == h
}

static BADGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A bolinha está acesa?
pub fn has_badge() -> bool {
    BADGE.load(Ordering::SeqCst)
}

/// Bolinha vermelha no canto do ícone na barra de tarefas. Chamar só da thread da interface.
pub fn set_badge(on: bool) {
    use windows::Win32::{
        Foundation::HWND,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::{
            Shell::{ITaskbarList3, TaskbarList},
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    };
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd == 0 || BADGE.swap(on, Ordering::SeqCst) == on {
        return;
    }
    unsafe {
        let Ok(bar) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
        if bar.HrInit().is_err() {
            return;
        }
        let window = HWND(hwnd as *mut core::ffi::c_void);
        let icon = if on { dot_icon() } else { HICON::default() };
        let _ = bar.SetOverlayIcon(window, icon, windows::core::w!("Mensagens novas"));
        // o Windows guarda uma cópia
        if !icon.is_invalid() {
            let _ = DestroyIcon(icon);
        }
    }
}

/// Pontos de uma bola vermelha com borda branca, 32x32, em BGRA.
fn dot_pixels() -> Vec<u8> {
    let mut px = vec![0u8; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let d = ((x as f32 - 15.5).powi(2) + (y as f32 - 15.5).powi(2)).sqrt();
            let color: [u8; 4] = if d <= 12.5 {
                [0x43, 0x3f, 0xf2, 0xff]
            } else if d <= 15.5 {
                [0xff, 0xff, 0xff, 0xff]
            } else {
                continue;
            };
            px[(y * 32 + x) * 4..][..4].copy_from_slice(&color);
        }
    }
    px
}

unsafe fn dot_icon() -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::{
        Graphics::Gdi::{CreateBitmap, DeleteObject},
        UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO},
    };
    let px = dot_pixels();
    // a transparência vem do canal alfa; a máscara só precisa existir
    let mask = [0u8; 32 * 32 / 8];
    unsafe {
        let color = CreateBitmap(32, 32, 1, 32, Some(px.as_ptr().cast()));
        let bits = CreateBitmap(32, 32, 1, 1, Some(mask.as_ptr().cast()));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: bits, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or(HICON::default());
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(bits.into());
        icon
    }
}

/// Janela principal (guardada quando aparece): o aviso do Windows precisa de uma.
pub(crate) fn main_hwnd() -> isize {
    MAIN_HWND.load(Ordering::SeqCst)
}

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTICE: AtomicU64 = AtomicU64::new(0);

fn copy_wide(dest: &mut [u16], text: &str) {
    let mut n = 0;
    for unit in text.encode_utf16().take(dest.len() - 1) {
        dest[n] = unit;
        n += 1;
    }
    dest[n] = 0;
}

/// Aviso do Windows (aparece no canto da tela e na central de notificações). Usa um ícone
/// temporário na bandeja, que some alguns segundos depois.
pub fn notify(title: &str, text: &str) -> bool {
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW},
            WindowsAndMessaging::{LoadIconW, IDI_APPLICATION},
        },
    };
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        return false;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd as *mut core::ffi::c_void;
    data.uID = 1;
    // começa do zero: um ícone antigo (do aviso anterior) faz o Windows ignorar o texto repetido
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    // ícone do próprio .exe (recurso 1); sem ele, o ícone padrão de programa
    data.hIcon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16) };
    if data.hIcon.is_null() {
        data.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
    }
    data.uFlags = NIF_ICON | NIF_TIP;
    copy_wide(&mut data.szTip, "Novinho");
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) } != 0;
    data.uFlags |= NIF_INFO;
    // o som é do próprio Novinho (e só quando a pessoa deixou); o do Windows tocaria por cima
    data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
    copy_wide(&mut data.szInfoTitle, title);
    // o Windows esconde o aviso se o texto vier vazio
    copy_wide(&mut data.szInfo, if text.trim().is_empty() { "(sem texto)" } else { text });
    let shown = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0;
    let this = NOTICE.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        // um aviso mais novo continua usando o ícone
        if NOTICE.load(Ordering::SeqCst) != this {
            return;
        }
        let mut gone: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        gone.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        gone.hWnd = hwnd as *mut core::ffi::c_void;
        gone.uID = 1;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &gone) };
    });
    added && shown
}

const DUCK_KEY: &str = "Software\\Microsoft\\Multimedia\\Audio\0";
const DUCK_VALUE: &str = "UserDuckingPreference\0";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// O que o Windows faz com os outros sons quando há uma chamada (`None` = nunca foi configurado).
pub fn ducking_preference() -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (key, value) = (wide(DUCK_KEY), wide(DUCK_VALUE));
    let (mut data, mut size) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size)
    };
    (r == 0).then_some(data)
}

/// Grava (ou, com `None`, apaga) essa preferência. Devolve se deu certo.
pub fn set_ducking_preference(pref: Option<u32>) -> bool {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    let (key, value) = (wide(DUCK_KEY), wide(DUCK_VALUE));
    let r = unsafe {
        match pref {
            Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_DWORD, &v as *const u32 as *const _, 4),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()),
        }
    };
    r == 0
}

const RUN_KEY: &str = concat!(r"Software\Microsoft\Windows\CurrentVersion\Run", "\0");
const RUN_VALUE: &str = "Novinho\0";

/// O Novinho está marcado para abrir quando a pessoa entra no Windows?
pub fn autostart() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
    };
    r == 0
}

/// É o app instalado (não uma cópia de desenvolvimento ou de teste)?
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|e| e.parent().is_some_and(|d| d.ends_with("Programs/Novinho")))
}

/// Arquivo do ícone usado pelos atalhos, ao lado do app. O Windows guarda o ícone de um programa pelo caminho
/// e não troca quando o app é atualizado: mudou a marca, mude o nome deste arquivo (aqui e no instalador).
const SHORTCUT_ICON: &str = "novinho-2.ico";

/// Depois de uma atualização, faz os atalhos da pessoa (área de trabalho, menu Iniciar e barra de tarefas)
/// mostrarem a marca atual. Só mexe em atalho que abre este app e que não tem um ícone escolhido pela pessoa.
pub fn refresh_shortcuts() {
    if !installed() {
        return;
    }
    std::thread::spawn(|| {
        let Ok(exe) = std::env::current_exe() else { return };
        for lnk in shortcut_paths() {
            let _ = refresh_shortcut(&lnk, &exe);
        }
    });
}

fn shortcut_paths() -> Vec<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_RoamingAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let folder = |id| unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(std::path::PathBuf::from)
    };
    let pinned = folder(&FOLDERID_RoamingAppData).map(|d| d.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    [folder(&FOLDERID_Desktop), folder(&FOLDERID_Programs), pinned].into_iter().flatten().map(|d| d.join("Novinho.lnk")).filter(|p| p.exists()).collect()
}

/// Devolve se o atalho mudou.
fn refresh_shortcut(lnk: &std::path::Path, exe: &std::path::Path) -> windows::core::Result<bool> {
    use windows::{
        core::{Interface, HSTRING, PCWSTR},
        Win32::{
            System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READWRITE},
            UI::Shell::{IShellLinkW, SHChangeNotify, ShellLink, SHCNE_UPDATEITEM, SHCNF_PATHW, SLGP_RAWPATH},
        },
    };
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
    // o mesmo arquivo pode vir escrito de dois jeitos (nome curto do Windows, como RUNNER~1)
    let same = |a: &str, b: &std::path::Path| {
        a.eq_ignore_ascii_case(&b.to_string_lossy()) || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
    };
    let ico = exe.with_file_name(SHORTCUT_ICON);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        let path = HSTRING::from(lnk);
        file.Load(&path, STGM_READWRITE)?;
        let (mut target, mut icon, mut index) = ([0u16; 1024], [0u16; 1024], 0);
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        link.GetIconLocation(&mut icon, &mut index)?;
        let icon = text(&icon);
        if !same(&text(&target), exe) || !(icon.is_empty() || same(&icon, exe)) {
            return Ok(false);
        }
        if !ico.exists() {
            std::fs::write(&ico, include_bytes!("../../../assets/logo.ico")).map_err(|_| windows::core::Error::from_thread())?;
        }
        link.SetIconLocation(&HSTRING::from(ico.as_path()), 0)?;
        file.Save(PCWSTR::null(), true)?;
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr() as _), None);
    }
    Ok(true)
}

/// Liga/desliga a abertura junto com o Windows (só para esta conta do Windows). Devolve se deu certo.
pub fn set_autostart(on: bool) -> bool {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let r = if on {
        let Ok(exe) = std::env::current_exe() else { return false };
        let data = wide(&format!("\"{}\"\0", exe.display()));
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) }
    };
    r == 0
}

/// Traz a janela ao primeiro plano (ex.: link de convite aberto com o app em segundo plano).

pub fn focus(w: &slint::Window) {
    restore_from_tray();
    w.set_minimized(false);
    w.with_winit_window(|ww| ww.focus_window());
}

pub fn minimize(w: &slint::Window) {
    w.set_minimized(true);
}

/// Tira o estado maximizado na hora, antes da tela cheia: janela sem borda que continua
/// maximizada é cortada pelo winit na área sem a barra de tarefas. Vai direto no winit porque o
/// Slint, mudando as duas coisas juntas, aplica a tela cheia primeiro.
pub fn unmaximize_now(w: &slint::Window) {
    w.with_winit_window(|ww| ww.set_maximized(false));
}

pub fn toggle_maximize(w: &slint::Window) {
    w.set_maximized(!w.is_maximized());
}

#[cfg(test)]
mod shortcut_tests {
    /// Cria um atalho de verdade numa pasta temporária.
    fn make(lnk: &std::path::Path, target: &std::path::Path, icon: &str) {
        use windows::{core::{Interface, HSTRING}, Win32::{System::Com::*, UI::Shell::{IShellLinkW, ShellLink}}};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(target)).unwrap();
            if !icon.is_empty() {
                link.SetIconLocation(&HSTRING::from(icon), 0).unwrap();
            }
            link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(lnk), true).unwrap();
        }
    }

    #[test]
    fn atalho_ganha_a_marca_nova_uma_vez_e_o_da_pessoa_fica() {
        let d = std::env::temp_dir().join(format!("novinho-atalho-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, other, lnk) = (d.join("Novinho.exe"), d.join("Outro.exe"), d.join("Novinho.lnk"));
        std::fs::write(&exe, b"x").unwrap();
        std::fs::write(&other, b"x").unwrap();
        make(&lnk, &exe, "");
        assert_eq!(super::refresh_shortcut(&lnk, &exe), Ok(true));
        assert!(d.join(super::SHORTCUT_ICON).exists());
        assert_eq!(super::refresh_shortcut(&lnk, &exe), Ok(false)); // já está com a marca atual
        make(&lnk, &exe, r"C:\meu-icone.ico");
        assert_eq!(super::refresh_shortcut(&lnk, &exe), Ok(false)); // ícone escolhido pela pessoa
        make(&lnk, &other, "");
        assert_eq!(super::refresh_shortcut(&lnk, &exe), Ok(false)); // abre outro programa
        let _ = std::fs::remove_dir_all(&d);
    }
}
