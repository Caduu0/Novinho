//! Protocolo `novinho://` (registro do usuário, sem admin) e instância única por named pipe.
use std::{
    ffi::OsStr,
    io::{ErrorKind, Write},
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{ReadFile, PIPE_ACCESS_INBOUND},
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
            PIPE_WAIT,
        },
        Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ},
    },
};

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn pipe_name() -> String {
    format!(r"\\.\pipe\novinho-ipc-{}", std::env::var("USERNAME").unwrap_or_default())
}

unsafe fn reg_set(sub: &str, name: Option<&str>, val: &str) {
    let s = wide(sub);
    let v = wide(val);
    let n = name.map(wide);
    RegSetKeyValueW(
        HKEY_CURRENT_USER,
        s.as_ptr(),
        n.as_ref().map_or(null(), |n| n.as_ptr()),
        REG_SZ,
        v.as_ptr().cast(),
        (v.len() * 2) as u32,
    );
}

/// Registra `novinho://` para o usuário atual. Só escreve se o comando mudou (ex.: app movido).
pub fn register_protocol() {
    let Ok(exe) = std::env::current_exe() else { return };
    let cmd = format!("\"{}\" \"%1\"", exe.display());
    unsafe {
        let key = wide(r"Software\Classes\novinho\shell\open\command");
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            null(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        );
        if rc == 0 {
            let n = (len as usize / 2).saturating_sub(1).min(buf.len());
            if String::from_utf16_lossy(&buf[..n]) == cmd {
                return;
            }
        }
        reg_set(r"Software\Classes\novinho", None, "URL:Novinho");
        reg_set(r"Software\Classes\novinho", Some("URL Protocol"), "");
        reg_set(r"Software\Classes\novinho\shell\open\command", None, &cmd);
    }
}

/// Garante instância única. Se já existe outra, entrega `arg` a ela e devolve `None` (o chamador
/// deve sair). Senão vira a instância principal e devolve o canal com o que outras enviarem.
pub fn claim(arg: &str) -> Option<mpsc::Receiver<String>> {
    for _ in 0..5 {
        match std::fs::OpenOptions::new().write(true).open(pipe_name()) {
            Ok(mut f) => {
                let _ = f.write_all(arg.as_bytes());
                return None;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(_) => thread::sleep(Duration::from_millis(50)), // ocupado: tenta de novo
        }
    }
    let name = wide(&pipe_name());
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,
            0,
            4096,
            0,
            null(),
        )
    };
    let (tx, rx) = mpsc::channel();
    if h != INVALID_HANDLE_VALUE {
        let h = h as usize;
        thread::spawn(move || serve(h as HANDLE, tx));
    }
    Some(rx)
}

/// Bloqueia esperando conexões (sem gastar CPU); cada uma envia o texto recebido.
fn serve(h: HANDLE, tx: mpsc::Sender<String>) {
    loop {
        unsafe { ConnectNamedPipe(h, null_mut()) };
        let mut data = Vec::new();
        let mut buf = [0u8; 1024];
        while data.len() < 8192 {
            let mut n = 0u32;
            let ok = unsafe { ReadFile(h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, null_mut()) };
            if ok == 0 || n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
        unsafe { DisconnectNamedPipe(h) };
        if tx.send(String::from_utf8_lossy(&data).into_owned()).is_err() {
            unsafe { CloseHandle(h) };
            return;
        }
    }
}
