//! The Windows Open dialog, used to choose a program's executable: a game,
//! or an app that keeps its internet.
//!
//! Only the chosen file's *name* is sent to the service (ADR-017); the
//! path never leaves the UI.

use std::path::PathBuf;

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, w};

/// Shows the dialog over `owner` and returns the chosen file, or `None`
/// if the user cancelled.
pub fn pick_executable(owner: Option<HWND>, title: &str) -> windows::core::Result<Option<PathBuf>> {
    // SAFETY: COM calls on the UI thread; every returned string is freed.
    unsafe {
        // The windowing system has usually initialised COM on this thread
        // already; that result (or S_FALSE) is fine either way.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Programs (*.exe)"),
            pszSpec: w!("*.exe"),
        }])?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
        if let Err(err) = dialog.Show(owner) {
            return if err.code() == ERROR_CANCELLED.to_hresult() {
                Ok(None)
            } else {
                Err(err)
            };
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast_const().cast()));
        Ok(Some(PathBuf::from(path?)))
    }
}
