//! Named pipe server: current-user-only DACL, remote clients rejected, first-instance flag.

use crate::exec::Core;
use crate::worker::Backend;
use cua_protocol::{Request, Response};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::Arc;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub const MAX_REQUEST_BYTES: usize = 24 << 20;

/// SID string of the current user (S-1-5-21-...).
pub fn current_user_sid() -> Result<String, String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).map_err(|e| e.to_string())?;
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        GetTokenInformation(
            tok,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            len,
            &mut len,
        )
        .map_err(|e| e.to_string())?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(tu.User.Sid, &mut s).map_err(|e| e.to_string())?;
        let out = s.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(s.0 as *mut core::ffi::c_void)));
        out
    }
}

pub fn sddl_for(sid: &str) -> String {
    // Protected DACL: one ACE, full access for the current user only. No inheritance, no others.
    format!("D:P(A;;GA;;;{sid})")
}

fn handle_conn<B: Backend + 'static>(core: Arc<Core<B>>, file: std::fs::File) {
    let mut reader = BufReader::new(file.try_clone().expect("clone pipe"));
    let mut w = file;
    loop {
        let mut line = String::new();
        let n = match reader
            .by_ref()
            .take(MAX_REQUEST_BYTES as u64 + 1)
            .read_line(&mut line)
        {
            Ok(n) => n,
            Err(_) => return,
        };
        if n == 0 {
            return;
        }
        if line.len() > MAX_REQUEST_BYTES {
            let _ = writeln!(
                w,
                "{}",
                serde_json::to_string(&Response::Error {
                    message: "request too large".into()
                })
                .unwrap()
            );
            return;
        }
        let (resp, shutdown) = match serde_json::from_str::<Request>(line.trim()) {
            Ok(req) => {
                let sd = matches!(req, Request::Shutdown);
                (core.handle(req), sd)
            }
            Err(e) => (
                Response::Error {
                    message: format!("bad request: {e}"),
                },
                false,
            ),
        };
        let s = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
        if writeln!(w, "{s}").is_err() || w.flush().is_err() {
            return;
        }
        if shutdown {
            std::process::exit(0);
        }
    }
}

pub fn serve<B: Backend + 'static>(core: Arc<Core<B>>, pipe_name: &str) -> Result<(), String> {
    let sid = current_user_sid()?;
    let sddl: Vec<u16> = sddl_for(&sid).encode_utf16().chain([0]).collect();
    let name: Vec<u16> = pipe_name.encode_utf16().chain([0]).collect();
    let mut first = true;
    let mut fails = 0u32;
    loop {
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            if let Err(e) = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            ) {
                if first || fails >= 600 {
                    return Err(format!("sddl: {e}"));
                }
                fails += 1;
                eprintln!("sddl failed (retry {fails}): {e}");
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let mut open = PIPE_ACCESS_DUPLEX;
            if first {
                open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
            }
            let h = CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                Some(&sa),
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            if h == INVALID_HANDLE_VALUE || h.is_invalid() {
                let e = windows::core::Error::from_win32();
                // The first instance failing = name taken / no rights: fatal. A later instance failing is usually
                // transient (resources under load, release soak 12.12 lost a daemon here): back off and retry
                // instead of killing every live session; give up only after ~60 s of consecutive failures.
                if first || fails >= 600 {
                    return Err(format!("CreateNamedPipeW failed: {e}"));
                }
                fails += 1;
                eprintln!("CreateNamedPipeW failed (retry {fails}): {e}");
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            fails = 0;
            first = false;
            let connected = match ConnectNamedPipe(h, None) {
                Ok(()) => true,
                Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
            };
            if !connected {
                let _ = windows::Win32::Foundation::CloseHandle(h);
                continue;
            }
            let file = std::fs::File::from_raw_handle(h.0);
            let c = core.clone();
            std::thread::spawn(move || handle_conn(c, file));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_is_single_user_protected() {
        let s = sddl_for("S-1-5-21-1-2-3-1001");
        assert_eq!(s, "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)");
        assert!(!s.contains("WD") && !s.contains("BU") && !s.contains("AU"));
    }

    #[test]
    fn current_sid_looks_like_a_sid() {
        let s = current_user_sid().unwrap();
        assert!(s.starts_with("S-1-5-"), "{s}");
    }
}
