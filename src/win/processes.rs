//! The process list, from `NtQuerySystemInformation` - the call Task Manager
//! itself is built on.

use crate::model::DiskSource;
use crate::spi::{self, RawProc};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;

const PROCESS_INFORMATION: i32 = 5;
const SYSTEM_PID: u32 = 4;

pub struct ProcessList {
    /// `u64` for the alignment the call needs. Kept between the calls.
    buf: Vec<u64>,
    disk: DiskSource,
}

impl ProcessList {
    pub fn open() -> Result<Self, String> {
        let mut list = ProcessList {
            buf: vec![0; 64 * 1024],
            disk: DiskSource::Physical,
        };
        // Windows Server and old builds of Windows 10 do not count disk bytes
        // per process. Where they are counted, the System process always has
        // some: it writes the file system journal.
        let counted = |p: &RawProc| p.pid == SYSTEM_PID && p.write_bytes > 0;
        if !list.read()?.iter().any(counted) {
            list.disk = DiskSource::AllIo;
        }
        Ok(list)
    }

    /// What `read_bytes` and `write_bytes` of the processes mean.
    pub fn disk_source(&self) -> DiskSource {
        self.disk
    }

    pub fn read(&mut self) -> Result<Vec<RawProc>, String> {
        for _ in 0..10 {
            let bytes = self.buf.len() * 8;
            let mut needed = 0u32;
            let status = unsafe {
                NtQuerySystemInformation(
                    PROCESS_INFORMATION,
                    self.buf.as_mut_ptr().cast(),
                    bytes as u32,
                    &mut needed,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                // Some room for processes that appear before the next try.
                let want = (needed as usize).max(bytes) + 64 * 1024;
                self.buf.resize(want.div_ceil(8), 0);
                continue;
            }
            if status < 0 {
                return Err(format!("NtQuerySystemInformation: 0x{status:08X}"));
            }
            let used = match needed as usize {
                0 => bytes,
                n => n.min(bytes),
            };
            let base = self.buf.as_ptr();
            let view = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), used) };
            let procs = spi::parse(view, base as u64, self.disk);
            if procs.is_empty() {
                return Err("the process list is empty".into());
            }
            return Ok(procs);
        }
        Err("the process list keeps growing".into())
    }
}
