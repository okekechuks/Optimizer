//! Real-time consumer of process start and stop events from the
//! Microsoft-Windows-Kernel-Process provider (GO-020).
//!
//! Needs administrator rights (or membership of Performance Log Users).
//! Events reach the sink on a dedicated consumer thread, in order. Event
//! loss is reported so the caller can rebuild its state from a snapshot.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_QUERY, EVENT_TRACE_CONTROL_STOP,
    EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2,
    EventTraceGuid, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    PROPERTY_DATA_DESCRIPTOR, ProcessTrace as ConsumeTrace, StartTraceW, TRACE_LEVEL_INFORMATION,
    TdhGetProperty, TdhGetPropertySize, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, PCWSTR, PWSTR, w};

use crate::identity::{ProcessInfo, ProcessKey};

/// Microsoft-Windows-Kernel-Process.
const KERNEL_PROCESS: GUID = GUID::from_u128(0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716);
/// WINEVENT_KEYWORD_PROCESS: process start and stop only.
const KEYWORD_PROCESS: u64 = 0x10;
const EVENT_PROCESS_START: u16 = 1;
const EVENT_PROCESS_STOP: u16 = 2;
/// RT_LostEvent opcodes (lost event, lost buffer, lost backing file), sent
/// under EventTraceGuid to a real-time consumer that missed data.
const LOST_OPCODES: [u8; 3] = [32, 33, 34];
const INVALID_PROCESSTRACE_HANDLE: u64 = u64::MAX;
/// Upper bound for one decoded property; process events are far smaller.
const MAX_PROPERTY_BYTES: u32 = 64 * 1024;
const NAME_CAPACITY: usize = 1024;

/// What the consumer reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraceEvent {
    Started(ProcessInfo),
    Stopped {
        key: ProcessKey,
        image: String,
    },
    /// The consumer missed events. Rebuild state from a snapshot.
    Lost,
    /// The trace ended without [`ProcessTrace::stop`] (for example another
    /// tool stopped the session). Carries the Win32 result of the consumer.
    /// No further events follow.
    Ended(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtwError {
    pub step: &'static str,
    pub code: u32,
}

impl fmt::Display for EtwError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ETW {} failed: {}",
            self.step,
            io::Error::from_raw_os_error(self.code as i32)
        )?;
        if self.code == ERROR_ACCESS_DENIED.0 {
            write!(
                f,
                " (process tracing needs administrator rights, and another program can refuse it)"
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for EtwError {}

fn check(step: &'static str, code: WIN32_ERROR) -> Result<(), EtwError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(EtwError { step, code: code.0 })
    }
}

type Sink = Box<dyn FnMut(TraceEvent) + Send>;

/// Lives on the consumer thread; ETW hands its address back to the callback.
struct Context {
    sink: Sink,
}

/// A running trace session and its consumer thread. Dropping it stops both.
pub struct ProcessTrace {
    session: CONTROLTRACE_HANDLE,
    stopping: Arc<AtomicBool>,
    consumer: Option<JoinHandle<()>>,
}

impl ProcessTrace {
    /// Starts a real-time session named `session_name` and delivers events
    /// to `sink` on a consumer thread.
    ///
    /// A session left behind under the same name by a run that was killed
    /// is stopped and replaced, so each caller must use a name only it uses.
    pub fn start<F>(session_name: &str, sink: F) -> Result<Self, EtwError>
    where
        F: FnMut(TraceEvent) + Send + 'static,
    {
        let name: Vec<u16> = session_name.encode_utf16().chain([0]).collect();
        if name.len() > NAME_CAPACITY {
            return Err(EtwError {
                step: "StartTrace (session name too long)",
                code: windows::Win32::Foundation::ERROR_INVALID_PARAMETER.0,
            });
        }
        let session = start_session(&name)?;
        // From here on, Drop stops the session if a later step fails.
        let mut trace = ProcessTrace {
            session,
            stopping: Arc::new(AtomicBool::new(false)),
            consumer: None,
        };
        // SAFETY: valid session handle and provider GUID; no filter parameters.
        let code = unsafe {
            EnableTraceEx2(
                session,
                &KERNEL_PROCESS,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                KEYWORD_PROCESS,
                0,
                0,
                None,
            )
        };
        check("EnableTraceEx2", code)?;
        trace.consumer = Some(spawn_consumer(
            &name,
            trace.stopping.clone(),
            Box::new(sink),
        )?);
        Ok(trace)
    }

    /// Stops the session and waits for the consumer to deliver what was
    /// already buffered.
    pub fn stop(self) {
        drop(self);
    }

    /// Events and buffers the session has lost so far, as counted by ETW.
    /// An increase means the tracked state may be stale.
    pub fn lost_count(&self) -> Option<u64> {
        let mut props = Properties::new(true);
        control(
            self.session,
            PCWSTR::null(),
            &mut props,
            EVENT_TRACE_CONTROL_QUERY,
        )
        .ok()?;
        let p = &props.props;
        Some(
            u64::from(p.EventsLost)
                + u64::from(p.RealTimeBuffersLost)
                + u64::from(p.LogBuffersLost),
        )
    }

    /// Stops a session left running under `session_name` by a run that was
    /// killed, so it does not hold kernel buffers until the next start.
    /// Returns true if there was one.
    pub fn stop_leftover(session_name: &str) -> bool {
        let name: Vec<u16> = session_name.encode_utf16().chain([0]).collect();
        let mut props = Properties::new(true);
        control(
            CONTROLTRACE_HANDLE::default(),
            PCWSTR(name.as_ptr()),
            &mut props,
            EVENT_TRACE_CONTROL_STOP,
        )
        .is_ok()
    }
}

impl Drop for ProcessTrace {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let mut props = Properties::new(true);
        let _ = control(
            self.session,
            PCWSTR::null(),
            &mut props,
            EVENT_TRACE_CONTROL_STOP,
        );
        if let Some(consumer) = self.consumer.take() {
            let _ = consumer.join();
        }
    }
}

/// EVENT_TRACE_PROPERTIES followed by the space ETW writes names into.
#[repr(C)]
struct Properties {
    props: EVENT_TRACE_PROPERTIES,
    logger_name: [u16; NAME_CAPACITY],
    log_file_name: [u16; NAME_CAPACITY],
}

impl Properties {
    /// `for_control`: room for ETW to return both names (ControlTrace).
    /// StartTrace must not be given a log file offset for a real-time session.
    fn new(for_control: bool) -> Box<Self> {
        let mut p = Box::new(Properties {
            props: EVENT_TRACE_PROPERTIES::default(),
            logger_name: [0; NAME_CAPACITY],
            log_file_name: [0; NAME_CAPACITY],
        });
        p.props.Wnode.BufferSize = size_of::<Self>() as u32;
        p.props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.props.Wnode.ClientContext = 1; // QueryPerformanceCounter timestamps
        p.props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        // Process events are rare: small buffers, flushed every second so
        // starts and stops arrive promptly.
        p.props.BufferSize = 16; // KB
        p.props.MinimumBuffers = 4;
        p.props.MaximumBuffers = 16;
        p.props.FlushTimer = 1;
        p.props.LoggerNameOffset = std::mem::offset_of!(Self, logger_name) as u32;
        if for_control {
            p.props.LogFileNameOffset = std::mem::offset_of!(Self, log_file_name) as u32;
        }
        p
    }
}

fn control(
    session: CONTROLTRACE_HANDLE,
    name: PCWSTR,
    props: &mut Properties,
    code: EVENT_TRACE_CONTROL,
) -> Result<(), EtwError> {
    // SAFETY: `props` is sized and laid out as Wnode.BufferSize says.
    check("ControlTrace", unsafe {
        ControlTraceW(session, name, &mut props.props, code)
    })
}

fn start_session(name: &[u16]) -> Result<CONTROLTRACE_HANDLE, EtwError> {
    let try_start = || {
        let mut props = Properties::new(false);
        let mut session = CONTROLTRACE_HANDLE::default();
        // SAFETY: NUL-terminated name; props sized as Wnode.BufferSize says.
        let code = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), &mut props.props) };
        (code, session)
    };
    let (mut code, mut session) = try_start();
    if code == ERROR_ALREADY_EXISTS {
        // Left behind by a run that was killed before it could stop it.
        let mut props = Properties::new(true);
        let _ = control(
            CONTROLTRACE_HANDLE::default(),
            PCWSTR(name.as_ptr()),
            &mut props,
            EVENT_TRACE_CONTROL_STOP,
        );
        (code, session) = try_start();
    }
    check("StartTrace", code)?;
    Ok(session)
}

fn spawn_consumer(
    name: &[u16],
    stopping: Arc<AtomicBool>,
    sink: Sink,
) -> Result<JoinHandle<()>, EtwError> {
    let mut context = Box::new(Context { sink });
    let mut name = name.to_vec();
    let mut logfile = EVENT_TRACE_LOGFILEW {
        LoggerName: PWSTR(name.as_mut_ptr()),
        Context: (&mut *context as *mut Context).cast(),
        ..Default::default()
    };
    logfile.Anonymous1.ProcessTraceMode =
        PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    logfile.Anonymous2.EventRecordCallback = Some(on_event);
    // SAFETY: `logfile` is fully initialised; ETW copies the name. The
    // context box is moved into the consumer thread below and outlives
    // ConsumeTrace, the only caller of the callback.
    let handle = unsafe { OpenTraceW(&mut logfile) };
    if handle.Value == INVALID_PROCESSTRACE_HANDLE {
        let code = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
        return Err(EtwError {
            step: "OpenTrace",
            code,
        });
    }
    std::thread::Builder::new()
        .name("etw-process-trace".into())
        .spawn(move || {
            let mut context = context;
            // SAFETY: valid handle from OpenTraceW; blocks until the session stops.
            let code = unsafe { ConsumeTrace(&[handle], None, None) };
            // SAFETY: closed once, after consumption ended.
            let _ = unsafe { CloseTrace(handle) };
            if !stopping.load(Ordering::SeqCst) {
                (context.sink)(TraceEvent::Ended(code.0));
            }
        })
        .map_err(|e| {
            // SAFETY: the thread never started, so the handle is unused.
            let _ = unsafe { CloseTrace(handle) };
            EtwError {
                step: "start consumer thread",
                code: e.raw_os_error().unwrap_or(0) as u32,
            }
        })
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: ETW passes a record valid for this call. UserContext is the
    // Context owned by this (the consumer) thread for the life of the trace.
    let Some(record) = (unsafe { record.as_ref() }) else {
        return;
    };
    let Some(context) = (unsafe { record.UserContext.cast::<Context>().as_mut() }) else {
        return;
    };
    if let Some(event) = decode(record) {
        (context.sink)(event);
    }
}

fn decode(record: &EVENT_RECORD) -> Option<TraceEvent> {
    let header = &record.EventHeader;
    if header.ProviderId == EventTraceGuid {
        return LOST_OPCODES
            .contains(&header.EventDescriptor.Opcode)
            .then_some(TraceEvent::Lost);
    }
    if header.ProviderId != KERNEL_PROCESS {
        return None;
    }
    match header.EventDescriptor.Id {
        EVENT_PROCESS_START => {
            let key = ProcessKey::new(
                read_u32(record, w!("ProcessID"))?,
                read_u64(record, w!("CreateTime"))?,
            );
            Some(TraceEvent::Started(ProcessInfo {
                key,
                parent_pid: read_u32(record, w!("ParentProcessID")).unwrap_or(0),
                session_id: read_u32(record, w!("SessionID")),
                image: read_string(record, w!("ImageName")).unwrap_or_default(),
            }))
        }
        EVENT_PROCESS_STOP => Some(TraceEvent::Stopped {
            key: ProcessKey::new(
                read_u32(record, w!("ProcessID"))?,
                read_u64(record, w!("CreateTime"))?,
            ),
            image: read_string(record, w!("ImageName")).unwrap_or_default(),
        }),
        _ => None,
    }
}

/// One top-level property, decoded by TDH from the provider's manifest.
fn property(record: &EVENT_RECORD, name: PCWSTR) -> Option<Vec<u8>> {
    let descriptor = [PROPERTY_DATA_DESCRIPTOR {
        PropertyName: name.0 as u64,
        ArrayIndex: u32::MAX, // not an array element
        Reserved: 0,
    }];
    let mut size = 0u32;
    // SAFETY: valid record for the duration of the callback; the name is a
    // static NUL-terminated string.
    let status = unsafe { TdhGetPropertySize(record, None, &descriptor, &mut size) };
    if status != ERROR_SUCCESS.0 || size == 0 || size > MAX_PROPERTY_BYTES {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: as above; TDH writes at most `buffer.len()` bytes.
    let status = unsafe { TdhGetProperty(record, None, &descriptor, &mut buffer) };
    (status == ERROR_SUCCESS.0).then_some(buffer)
}

fn read_u32(record: &EVENT_RECORD, name: PCWSTR) -> Option<u32> {
    let bytes = property(record, name)?;
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}

fn read_u64(record: &EVENT_RECORD, name: PCWSTR) -> Option<u64> {
    let bytes = property(record, name)?;
    Some(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
}

fn read_string(record: &EVENT_RECORD, name: PCWSTR) -> Option<String> {
    let bytes = property(record, name)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_admin_start_fails_cleanly_or_runs() {
        // Without administrator rights StartTrace is denied; with them the
        // session starts and stops. Either way nothing panics or leaks.
        match ProcessTrace::start("GameOptimizer-UnitTest", |_| {}) {
            Ok(trace) => {
                assert!(trace.lost_count().is_some());
                trace.stop();
            }
            Err(e) => assert!(!e.to_string().is_empty()),
        }
    }
}
