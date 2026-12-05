//! What tessera checks about a game's executable before it loads anything into it, when the
//! profile asks: its Authenticode signature (valid, and by the expected publisher) and its
//! file version. Read-only: nothing here changes the file or the system.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
    WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

/// The outcome of checking a file's embedded signature.
#[derive(Debug, PartialEq, Eq)]
pub enum Signature {
    /// Valid, chained to a trusted root, by this publisher.
    Valid(String),
    /// Not signed, or not valid; the WinVerifyTrust result.
    Invalid(i32),
}

/// Checks `path`'s embedded Authenticode signature (no revocation lookup: works offline).
pub fn signature(path: &Path) -> Signature {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the structs live through both calls; the state is closed with the second.
    unsafe {
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: wide.as_ptr(),
            hFile: null_mut(),
            pgKnownSubject: null_mut(),
        };
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous = WINTRUST_DATA_0 { pFile: &mut file };
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(null_mut(), &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        let mut result = Signature::Invalid(status);
        if status == 0 {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer = if prov.is_null() { null_mut() } else { WTHelperGetProvSignerFromChain(prov, 0, 0, 0) };
            if !signer.is_null() && (*signer).csCertChain > 0 && !(*signer).pasCertChain.is_null() {
                let cert = (*(*signer).pasCertChain).pCert;
                let mut buf = [0u16; 256];
                let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, null(), buf.as_mut_ptr(), buf.len() as u32);
                let name = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]);
                result = Signature::Valid(name);
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(null_mut(), &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        result
    }
}

/// The full path of a running process's executable.
pub fn process_image(pid: u32) -> Option<PathBuf> {
    // SAFETY: a query-only handle, closed below; the length is bounded by the buffer.
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// Checks the executable against a profile's gates. `Ok` with a line saying what was
/// checked; `Err` with why the profile refuses it.
pub fn check(exe: &Path, signer: &str, builds: &[String]) -> Result<String, String> {
    let mut seen = Vec::new();
    if !signer.is_empty() {
        match signature(exe) {
            Signature::Valid(name) if name == signer => seen.push(format!("signed by {name}")),
            Signature::Valid(name) => return Err(format!("{} is signed by {name:?}, the profile expects {signer:?}", exe.display())),
            Signature::Invalid(code) => {
                return Err(format!("{} has no valid signature (WinVerifyTrust {:#010x}); the profile expects one by {signer:?}", exe.display(), code as u32))
            }
        }
    }
    if !builds.is_empty() {
        let v = tessera_sdk::version::file_version(exe);
        if !tessera_sdk::version::matches(builds, v.as_deref()) {
            return Err(format!(
                "{} is version {}, which the profile does not accept (accepted: {})",
                exe.display(),
                v.as_deref().unwrap_or("(none)"),
                builds.join(", ")
            ));
        }
        seen.push(format!("version {}", v.unwrap_or_default()));
    }
    Ok(seen.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_file_is_refused() {
        // This test binary is not signed.
        let me = std::env::current_exe().unwrap();
        assert!(matches!(signature(&me), Signature::Invalid(_)));
        assert!(check(&me, "Anyone", &[]).is_err());
        assert!(check(&me, "", &[]).is_ok());
        assert!(check(&me, "", &["1.0.0.0".into()]).is_err());
    }
}
