//! Full process list (GO-021), taken at startup and after ETW event loss.

use std::io;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_NATIVE, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use crate::identity::{self, ProcessInfo, ProcessKey, UNKNOWN_CREATE_TIME};

/// Longest NT path Windows can return, in UTF-16 units.
const MAX_NT_PATH: usize = 32_768;

/// Lists running processes.
///
/// Details that cannot be read for a process (access denied, or a kernel
/// pseudo-process with no image file) are left unknown rather than failing
/// the snapshot. A process that exits while the list is being read, and
/// whose PID is immediately reused, is left out: its successor is reported
/// by ETW.
pub fn snapshot() -> io::Result<Vec<ProcessInfo>> {
    // SAFETY: plain Win32 call; the handle is closed by the guard.
    let snap = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut path = vec![0u16; MAX_NT_PATH];
    let mut processes = Vec::with_capacity(512);
    // SAFETY: `entry` is a correctly sized PROCESSENTRY32W.
    unsafe { Process32FirstW(snap.0, &mut entry) }?;
    loop {
        // PID 0 is the idle pseudo-process; ETW never reports it.
        if entry.th32ProcessID != 0
            && let Some(info) = describe(&entry, &mut path)
        {
            processes.push(info);
        }
        // SAFETY: as above. Fails with ERROR_NO_MORE_FILES at the end.
        if unsafe { Process32NextW(snap.0, &mut entry) }.is_err() {
            break;
        }
    }
    Ok(processes)
}

fn describe(entry: &PROCESSENTRY32W, path: &mut [u16]) -> Option<ProcessInfo> {
    let pid = entry.th32ProcessID;
    let listed = from_wide(&entry.szExeFile);
    let (create_time, image) = match query(pid, path) {
        Some((create_time, Some(image))) => {
            // The listed process exited and its PID went to another program
            // between listing and opening it.
            if identity::file_name(&image).to_lowercase() != listed.to_lowercase() {
                return None;
            }
            (create_time, image)
        }
        Some((create_time, None)) => (create_time, listed),
        None => (UNKNOWN_CREATE_TIME, listed),
    };
    let mut session = 0u32;
    // SAFETY: writes one u32.
    let session_id = unsafe { ProcessIdToSessionId(pid, &mut session) }
        .ok()
        .map(|()| session);
    Some(ProcessInfo {
        key: ProcessKey::new(pid, create_time),
        parent_pid: entry.th32ParentProcessID,
        session_id,
        image,
    })
}

/// Creation time and NT image path, or `None` if the process cannot be opened.
fn query(pid: u32, path: &mut [u16]) -> Option<(u64, Option<String>)> {
    // SAFETY: plain Win32 call; the handle is closed by the guard.
    let process =
        Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: four valid FILETIME out-pointers.
    let create_time = match unsafe {
        GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user)
    } {
        Ok(()) => filetime(created),
        Err(_) => UNKNOWN_CREATE_TIME,
    };
    let mut len = path.len() as u32;
    // SAFETY: `len` is the buffer size in UTF-16 units; on success it is the
    // length written, excluding the terminator.
    let image = unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_NATIVE,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()
    .map(|()| String::from_utf16_lossy(&path[..len as usize]));
    Some((create_time, image))
}

pub(crate) fn filetime(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned open by the call that created it.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_includes_this_process_with_full_identity() {
        let me = std::process::id();
        let all = snapshot().unwrap();
        let mine = all
            .iter()
            .find(|p| p.key.pid == me)
            .expect("own process listed");
        assert!(mine.key.create_time_known());
        assert!(mine.image.starts_with(r"\Device\"), "{}", mine.image);
        assert!(mine.file_name().to_lowercase().ends_with(".exe"));
        assert!(mine.session_id.is_some());
        assert!(all.len() > 10);
    }
}
