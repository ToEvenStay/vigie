//! Ouverture automatique avec la session, par la clé « Run » de l'utilisateur.

use crate::sys::wide;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Vigie";
const HIDDEN: &str = "--hidden";

pub fn enabled() -> bool {
    // SAFETY: textes terminés par un zéro ; on ne demande que l'existence de la valeur.
    unsafe {
        let (key, name) = (wide(KEY), wide(NAME));
        let (kind, data, size) = (null_mut(), null_mut(), null_mut());
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, kind, data, size)
            == ERROR_SUCCESS
    }
}

pub fn toggle() -> Result<(), String> {
    let (key, name) = (wide(KEY), wide(NAME));
    // SAFETY: textes terminés par un zéro ; la taille en octets inclut ce zéro.
    let code = unsafe {
        if enabled() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        } else {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = wide(format!("\"{}\" {HIDDEN}", exe.display()));
            let bytes = (command.len() * 2) as u32;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                bytes,
            )
        }
    };
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    Err(std::io::Error::from_raw_os_error(code as i32).to_string())
}

/// Vrai si c'est Windows qui vient d'ouvrir Vigie avec la session.
pub fn launched_at_login() -> bool {
    std::env::args().any(|a| a == HIDDEN)
}
