//! Which programs have an audio session (OPTIMIZATION_SAFETY §3.3: "audio
//! services and active audio applications").
//!
//! Read from the Windows audio session manager of every active playback and
//! recording device. A program that is playing, recording, or merely has an
//! open session counts: lowering the priority of a voice chat that is idle
//! right now would still hurt when it speaks.

use std::collections::HashMap;
use std::io;

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eAll,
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
#[derive(Clone, Debug, Default)]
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

    pub fn len(&self) -> usize {
        self.by_pid.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_pid.is_empty()
    }
}

/// Lists audio sessions now. Fails if the audio system cannot be queried,
/// which classification treats as "audio use unknown" and protects
/// accordingly. A machine without audio devices gives an empty list.
pub fn sessions() -> io::Result<AudioSessions> {
    let _com = Com::init()?;
    let mut found = AudioSessions::default();
    // SAFETY: COM is initialised on this thread for the duration of the
    // calls below, and every interface is released when dropped.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = enumerator.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)?;
        for index in 0..devices.GetCount()? {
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
    }
    Ok(found)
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
