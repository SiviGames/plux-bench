//! Network bytes per process.
//!
//! Windows has no counter for this. The kernel can report every send and
//! receive as an event (provider `Microsoft-Windows-Kernel-Network`); Resource
//! Monitor works the same way. Listening needs administrator rights. Only the
//! process id, the size and "is it this computer?" are used; addresses are not
//! stored, and the content is not in the events at all.

use super::util::wide;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::Threading::CreateMutexW;

/// So many recordings can listen at the same time.
const SESSIONS: u32 = 4;
const KERNEL_NETWORK: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
/// IPv4 and IPv6 events of the provider.
const KEYWORDS: u64 = 0x10 | 0x20;

#[derive(Default)]
struct Shared {
    /// (received, sent) since the last [`NetTrace::take`].
    bytes: Mutex<HashMap<u32, (u64, u64)>>,
    ended: AtomicBool,
}

pub struct NetTrace {
    session: CONTROLTRACE_HANDLE,
    trace: PROCESSTRACE_HANDLE,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Events that Windows has dropped so far.
    lost: u32,
    /// Whether some part of the traffic was missed.
    incomplete: bool,
    /// Dropped last: the name is taken until the session has been stopped.
    _name: SessionName,
}

/// A session name that no other running plux-bench uses. The mutex disappears
/// with its process even if that is killed, while the session stays. So a
/// session with a free name is a leftover and may be stopped.
struct SessionName {
    name: Vec<u16>,
    mutex: HANDLE,
}

impl SessionName {
    fn reserve() -> Option<Self> {
        (1..=SESSIONS).find_map(|n| {
            let name = format!("plux-bench-network-{n}");
            let lock = wide(format!("Global\\{name}"));
            let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, lock.as_ptr()) };
            let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if mutex.is_null() {
                return None;
            }
            let this = SessionName {
                name: wide(name),
                mutex,
            };
            (!taken).then_some(this)
        })
    }
}

impl Drop for SessionName {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.mutex) };
    }
}

/// `EVENT_TRACE_PROPERTIES` followed by the room Windows needs for the name.
#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut p = Properties {
        head: EVENT_TRACE_PROPERTIES::default(),
        name: [0; 64],
    };
    p.head.Wnode.BufferSize = size_of::<Properties>() as u32;
    p.head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.head.Wnode.ClientContext = 1; // timestamps from QueryPerformanceCounter
    p.head.BufferSize = 64; // KB
    p.head.MinimumBuffers = 8;
    p.head.MaximumBuffers = 64;
    p.head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.head.FlushTimer = 1; // second
    p.head.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    p
}

/// Returns the state of the session, if Windows has told it.
fn control(
    session: CONTROLTRACE_HANDLE,
    name: *const u16,
    code: EVENT_TRACE_CONTROL,
) -> Option<EVENT_TRACE_PROPERTIES> {
    let mut p = properties();
    let status = unsafe { ControlTraceW(session, name, &mut p.head, code) };
    (status == ERROR_SUCCESS).then_some(p.head)
}

impl NetTrace {
    /// `None` without administrator rights.
    pub fn open() -> Option<Self> {
        let reserved = SessionName::reserve()?;
        let name = &reserved.name;
        let mut session = CONTROLTRACE_HANDLE::default();
        let mut start =
            || unsafe { StartTraceW(&mut session, name.as_ptr(), &mut properties().head) };
        let mut status = start();
        if status == ERROR_ALREADY_EXISTS {
            // Left over from a run that was killed: sessions outlive processes.
            control(
                CONTROLTRACE_HANDLE::default(),
                name.as_ptr(),
                EVENT_TRACE_CONTROL_STOP,
            );
            status = start();
        }
        if status != ERROR_SUCCESS {
            return None;
        }

        let shared = Arc::new(Shared::default());
        let mut trace = NetTrace {
            session,
            trace: PROCESSTRACE_HANDLE { Value: u64::MAX },
            shared: shared.clone(),
            thread: None,
            lost: 0,
            incomplete: false,
            _name: reserved,
        };
        unsafe {
            let enabled = EnableTraceEx2(
                session,
                &KERNEL_NETWORK,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                TRACE_LEVEL_INFORMATION as u8,
                KEYWORDS,
                0,
                0,
                std::ptr::null(),
            );
            if enabled != ERROR_SUCCESS {
                return None;
            }
            let mut session_name = trace._name.name.clone();
            let mut log = EVENT_TRACE_LOGFILEW {
                LoggerName: session_name.as_mut_ptr(),
                // Valid for as long as `trace.shared` lives: `drop` joins the
                // thread before releasing it.
                Context: Arc::as_ptr(&shared) as *mut c_void,
                ..Default::default()
            };
            log.Anonymous1.ProcessTraceMode =
                PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            trace.trace = OpenTraceW(&mut log);
        }
        if trace.trace.Value == u64::MAX {
            return None;
        }
        let handle = trace.trace.Value;
        trace.thread = std::thread::Builder::new()
            .name("network".into())
            .spawn(move || {
                let handle = PROCESSTRACE_HANDLE { Value: handle };
                unsafe { ProcessTrace(&handle, 1, std::ptr::null(), std::ptr::null()) };
                shared.ended.store(true, Ordering::Relaxed);
            })
            .ok();
        trace.thread.is_some().then_some(trace)
    }

    /// Asks Windows to deliver the events it still holds in its buffers.
    pub fn flush(&self) {
        control(self.session, std::ptr::null(), EVENT_TRACE_CONTROL_FLUSH);
    }

    /// Bytes since the previous call. `None` if some are missing, because
    /// Windows has dropped events or the session is gone: too little traffic
    /// must not look like a measurement.
    pub fn take(&mut self) -> Option<HashMap<u32, (u64, u64)>> {
        let bytes = std::mem::take(&mut *lock(&self.shared.bytes));
        let state = control(self.session, std::ptr::null(), EVENT_TRACE_CONTROL_QUERY);
        let lost = state.map_or(self.lost, |s| {
            s.EventsLost
                .saturating_add(s.RealTimeBuffersLost)
                .saturating_add(s.LogBuffersLost)
        });
        let missing = lost != self.lost || self.shared.ended.load(Ordering::Relaxed);
        self.lost = lost;
        self.incomplete |= missing;
        (!missing).then_some(bytes)
    }

    /// Whether some part of the traffic was missed since the start.
    pub fn incomplete(&self) -> bool {
        self.incomplete
    }
}

impl Drop for NetTrace {
    fn drop(&mut self) {
        control(self.session, std::ptr::null(), EVENT_TRACE_CONTROL_STOP);
        if self.trace.Value != u64::MAX {
            unsafe { CloseTrace(self.trace) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let r = &*record;
    if r.EventHeader.ProviderId.data1 != KERNEL_NETWORK.data1 || r.UserData.is_null() {
        return;
    }
    let data = std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize);
    let Some((pid, received, sent)) = decode(r.EventHeader.EventDescriptor.Id, data) else {
        return;
    };
    let shared = &*r.UserContext.cast::<Shared>();
    let mut bytes = lock(&shared.bytes);
    let e = bytes.entry(pid).or_default();
    e.0 += received;
    e.1 += sent;
}

/// Returns (process id, received, sent) for the data events of the provider.
/// All of them start with: pid u32, size u32, destination and source address.
fn decode(id: u16, data: &[u8]) -> Option<(u32, u64, u64)> {
    let (sent, address) = match id {
        10 | 42 => (true, 4), // TCP, UDP over IPv4
        11 | 43 => (false, 4),
        26 | 58 => (true, 16), // TCP, UDP over IPv6
        27 | 59 => (false, 16),
        _ => return None,
    };
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let (pid, size) = (word(0)?, u64::from(word(4)?));
    let to = data.get(8..8 + address)?;
    let from = data.get(8 + address..8 + 2 * address)?;
    if to == from || is_loopback(to) || is_loopback(from) {
        return None; // never leaves this computer
    }
    Some(if sent { (pid, 0, size) } else { (pid, size, 0) })
}

fn is_loopback(address: &[u8]) -> bool {
    match address {
        [first, _, _, _] => *first == 127,
        // ::1 and ::ffff:127.x.x.x
        [zeros @ .., 1] if zeros.iter().all(|&b| b == 0) => true,
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 127, ..] => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(pid: u32, size: u32, to: &[u8], from: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(pid.to_le_bytes());
        d.extend(size.to_le_bytes());
        d.extend(to);
        d.extend(from);
        d.extend([0; 8]);
        d
    }

    #[test]
    fn data_events_are_decoded() {
        let v4 = event(7, 1200, &[192, 0, 2, 1], &[10, 0, 0, 2]);
        assert_eq!(decode(42, &v4), Some((7, 0, 1200)));
        assert_eq!(decode(11, &v4), Some((7, 1200, 0)));
        assert_eq!(decode(12, &v4), None);
        let v6 = event(8, 99, &[0x20; 16], &[0x21; 16]);
        assert_eq!(decode(59, &v6), Some((8, 99, 0)));
        assert_eq!(decode(58, &v6[..20]), None);
    }

    #[test]
    fn traffic_within_the_computer_is_not_network() {
        let mut one = [0u8; 16];
        one[15] = 1;
        assert_eq!(
            decode(10, &event(7, 5, &[127, 0, 0, 1], &[127, 0, 0, 1])),
            None
        );
        assert_eq!(
            decode(10, &event(7, 5, &[10, 0, 0, 2], &[10, 0, 0, 2])),
            None
        );
        assert_eq!(decode(26, &event(7, 5, &one, &one)), None);
    }
}
