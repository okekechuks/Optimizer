//! Which programs have an audio session (OPTIMIZATION_SAFETY §3.3: "audio
//! services and active audio applications").
//!
//! Read from the Windows audio session manager of every active playback and
//! recording device. A program that is playing, recording, or merely has an
//! open session counts: lowering the priority of a voice chat that is idle
//! right now would still hurt when it speaks.
//!
//! Read as SYSTEM in session 0 the list misses the programs the user runs
//! (seen on Windows 11 build 26200), so the service never reads it itself:
//! the UI reads it in the user's session and reports it (ADR-021).

use std::collections::HashMap;
use std::io;

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceCollection, IMMDeviceEnumerator, MMDeviceEnumerator, eAll,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::Interface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioState {
    /// An open session that is not playing or recording at the moment.
    Idle,
    /// Playing or recording.
    Active,
}

/// Audio sessions by process ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSessions {
    by_pid: HashMap<u32, AudioState>,
}

impl AudioSessions {
    /// Records a session. A process with several keeps the most active.
    pub fn insert(&mut self, pid: u32, state: AudioState) {
        let entry = self.by_pid.entry(pid).or_insert(state);
        if state == AudioState::Active {
            *entry = AudioState::Active;
        }
    }

    pub fn state(&self, pid: u32) -> Option<AudioState> {
        self.by_pid.get(&pid).copied()
    }

    /// Every process with a session, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, AudioState)> + '_ {
        self.by_pid.iter().map(|(&pid, &state)| (pid, state))
    }

    pub fn len(&self) -> usize {
        self.by_pid.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_pid.is_empty()
    }
}

/// Lists audio sessions now. A machine without audio devices gives an empty
/// list.
///
/// Fails as a whole if any device cannot be read, and says which: skipping
/// that device would hide its sessions, and a program talking through it
/// would then look silent. Classification treats a failure as "audio use
/// unknown" and protects accordingly; the caller logs the error.
pub fn sessions() -> io::Result<AudioSessions> {
    let _com = Com::init()?;
    let mut found = AudioSessions::default();
    // SAFETY: COM is initialised on this thread for the duration of the
    // calls below, and every interface is released when dropped.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(context("opening the audio device list"))?;
        let devices = enumerator
            .EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)
            .and_then(|devices| Ok((devices.GetCount()?, devices)))
            .map_err(context("listing audio devices"));
        let (count, devices) = devices?;
        for index in 0..count {
            device_sessions(&devices, index, &mut found).map_err(context(format!(
                "reading audio device {} of {count}",
                index + 1
            )))?;
        }
    }
    Ok(found)
}

/// Turns a COM error into one that says what was being done.
fn context(what: impl Into<String>) -> impl FnOnce(windows::core::Error) -> io::Error {
    let what = what.into();
    move |e| io::Error::other(format!("{what}: {e}"))
}

/// Adds the sessions of one device.
///
/// # Safety
/// COM must be initialised on this thread.
unsafe fn device_sessions(
    devices: &IMMDeviceCollection,
    index: u32,
    found: &mut AudioSessions,
) -> windows::core::Result<()> {
    // SAFETY: the caller keeps COM initialised.
    unsafe {
        let manager: IAudioSessionManager2 = devices.Item(index)?.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for slot in 0..list.GetCount()? {
            let control = list.GetSession(slot)?;
            let state = control.GetState()?;
            if state == AudioSessionStateExpired {
                continue;
            }
            let pid = control.cast::<IAudioSessionControl2>()?.GetProcessId()?;
            // PID 0 is the system sounds session.
            if pid != 0 {
                let state = if state == AudioSessionStateActive {
                    AudioState::Active
                } else {
                    AudioState::Idle
                };
                found.insert(pid, state);
            }
        }
    }
    Ok(())
}

/// COM for this thread, undone on drop if this call did it.
struct Com(bool);

impl Com {
    fn init() -> io::Result<Self> {
        // SAFETY: plain COM initialisation.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() {
            Ok(Self(true))
        } else if result == RPC_E_CHANGED_MODE {
            // Already initialised another way by the caller; usable as is.
            Ok(Self(false))
        } else {
            Err(io::Error::from(windows::core::Error::from(result)))
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `init`.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_active_session_of_a_process_wins() {
        let mut s = AudioSessions::default();
        s.insert(5, AudioState::Idle);
        assert_eq!(s.state(5), Some(AudioState::Idle));
        s.insert(5, AudioState::Active);
        s.insert(5, AudioState::Idle);
        assert_eq!(s.state(5), Some(AudioState::Active));
        assert_eq!((s.state(6), s.len(), s.is_empty()), (None, 1, false));
    }

    #[test]
    fn this_machines_audio_sessions_can_be_listed() {
        let sessions = sessions().expect("the audio system should answer");
        eprintln!("{} process(es) with an audio session", sessions.len());
        // Listing again (COM set up and torn down twice) still works.
        assert!(super::sessions().is_ok());
    }
}
