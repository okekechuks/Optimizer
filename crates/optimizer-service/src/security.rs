//! Security descriptors built from SDDL, for the IPC pipe and the data folder.

use std::ffi::c_void;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    ACL, GetSecurityDescriptorDacl, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
};
use windows::core::{BOOL, PCWSTR};

/// The IPC pipe:
/// - SYSTEM and Administrators: full access.
/// - Owner (the service's own identity): full access, so it can create
///   further pipe instances.
/// - Interactive users: read/write only. FILE_CREATE_PIPE_INSTANCE is
///   excluded (0x12019B = generic read | generic write without
///   FILE_APPEND_DATA), so a user process cannot create a competing pipe
///   instance. Network logons are not included and remote clients are
///   rejected separately by the server options.
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x12019b;;;IU)";

/// The data folder and everything in it (protected, so nothing is inherited
/// from ProgramData, which lets standard users create files in subfolders):
/// - SYSTEM, Administrators and the folder's owner: full control. The owner
///   is SYSTEM or Administrators for the service; for the console
///   development mode it is the developer, who needs to write there.
/// - Users: read and list only (0x1200A9), so they can read the logs.
pub const DATA_DIR_SDDL: &str =
    "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)(A;OICI;0x1200a9;;;BU)";

/// A private subfolder (the recovery journal): like the data folder but
/// without access for Users, because it holds the original state of what the
/// service changed.
pub const PRIVATE_DIR_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)";

pub struct SecurityDescriptor {
    descriptor: PSECURITY_DESCRIPTOR,
    attributes: SECURITY_ATTRIBUTES,
}

impl SecurityDescriptor {
    pub fn from_sddl(sddl: &str) -> windows::core::Result<Self> {
        let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: NUL-terminated string; the descriptor is freed in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self {
            descriptor,
            attributes: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            },
        })
    }

    /// SECURITY_ATTRIBUTES pointing at this descriptor. Valid while `self` is alive.
    pub fn attributes(&self) -> &SECURITY_ATTRIBUTES {
        &self.attributes
    }

    /// Raw pointer for `ServerOptions::create_with_security_attributes_raw`.
    pub fn as_raw(&mut self) -> *mut c_void {
        (&mut self.attributes as *mut SECURITY_ATTRIBUTES).cast()
    }

    /// The DACL inside this descriptor. Valid while `self` is alive.
    pub fn dacl(&self) -> windows::core::Result<*const ACL> {
        let (mut present, mut defaulted) = (BOOL::default(), BOOL::default());
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: valid descriptor; out-pointers are valid.
        unsafe {
            GetSecurityDescriptorDacl(self.descriptor, &mut present, &mut dacl, &mut defaulted)?
        };
        Ok(dacl)
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_parse_and_have_a_dacl() {
        for sddl in [PIPE_SDDL, DATA_DIR_SDDL, PRIVATE_DIR_SDDL] {
            let sd = SecurityDescriptor::from_sddl(sddl).unwrap();
            assert!(!sd.dacl().unwrap().is_null(), "{sddl}");
        }
    }
}
