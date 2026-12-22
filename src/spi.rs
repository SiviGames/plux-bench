//! Parser for the process list returned by `NtQuerySystemInformation`.
//!
//! One call returns every process with its times, memory and I/O counters.
//! No process is opened, so nothing is ever attached to the measured programs.
//!
//! Since Windows 10 1709 every entry ends with an extension that is not in the
//! official documentation. It has the bytes that really went to or came from a
//! disk; the documented counters also include cached files, pipes and devices.
//!
//! The parser works on plain bytes with bounds checks; layouts are the 64-bit
//! ones. It is separate from the system call so that it can be tested anywhere.

use crate::model::DiskSource;

/// Counters of one process, cumulative since it started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawProc {
    pub pid: u32,
    pub parent: u32,
    /// Creation time, 100 ns units.
    pub created: u64,
    pub name: String,
    /// Kernel + user time, 100 ns units.
    pub cpu_time: u64,
    /// CPU cycles, counted by the scheduler.
    pub cycles: u64,
    pub private_working_set: u64,
    pub commit: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

const HEADER: usize = 0x100;
const THREAD: usize = 80;
/// The start of the extension that has to be present: five disk counters and
/// the number of context switches.
const EXTENSION: usize = 48;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Parses the whole buffer. `base` is the address the buffer had during the
/// call: image names are stored as absolute pointers into the buffer.
pub fn parse(buf: &[u8], base: u64, disk: DiskSource) -> Vec<RawProc> {
    let mut out = Vec::with_capacity(400);
    let mut at = 0;
    while let Some(entry) = buf.get(at..) {
        let Some(next) = u32_at(entry, 0) else { break };
        let len = if next == 0 {
            entry.len()
        } else {
            (next as usize).min(entry.len())
        };
        let Some(p) = parse_entry(&entry[..len], buf, base, disk) else {
            break;
        };
        out.push(p);
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    out
}

fn parse_entry(e: &[u8], buf: &[u8], base: u64, disk: DiskSource) -> Option<RawProc> {
    if e.len() < HEADER {
        return None;
    }
    let threads = u32_at(e, 0x04)? as usize;
    let mut p = RawProc {
        private_working_set: u64_at(e, 0x08)?,
        cycles: u64_at(e, 0x18)?,
        created: u64_at(e, 0x20)?,
        cpu_time: u64_at(e, 0x28)?.wrapping_add(u64_at(e, 0x30)?),
        name: name_at(e, buf, base).unwrap_or_default(),
        pid: u64_at(e, 0x50)? as u32,
        parent: u64_at(e, 0x58)? as u32,
        commit: u64_at(e, 0xC8)?,
        read_bytes: u64_at(e, 0xE8)?,
        write_bytes: u64_at(e, 0xF0)?,
    };
    if disk == DiskSource::Physical {
        (p.read_bytes, p.write_bytes) = disk_bytes(e, threads, buf, base).unwrap_or_default();
    }
    Some(p)
}

/// (read, written) from the extension, which lies between the threads and the
/// name. Older versions of Windows have the name right after the threads.
fn disk_bytes(e: &[u8], threads: usize, buf: &[u8], base: u64) -> Option<(u64, u64)> {
    let at = HEADER + threads.checked_mul(THREAD)?;
    let entry = e.as_ptr() as usize - buf.as_ptr() as usize;
    let end = match u64_at(e, 0x40)? {
        0 => e.len(),
        name => (name.checked_sub(base)? as usize).checked_sub(entry)?,
    };
    if end < at.checked_add(EXTENSION)? {
        return None;
    }
    Some((u64_at(e, at)?, u64_at(e, at + 8)?))
}

/// Reads the `UNICODE_STRING` at 0x38 and keeps only the file name.
fn name_at(e: &[u8], buf: &[u8], base: u64) -> Option<String> {
    let len = u16::from_le_bytes(e.get(0x38..0x3A)?.try_into().ok()?) as usize;
    let start = u64_at(e, 0x40)?.checked_sub(base)? as usize;
    let units: Vec<u16> = buf
        .get(start..start.checked_add(len)?)?
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = String::from_utf16_lossy(&units);
    Some(s.rsplit('\\').next().unwrap_or(&s).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x7000_0000;

    /// Builds one entry the way Windows lays it out; `next` is patched later.
    fn entry(at: usize, pid: u32, name: &str, threads: u32, extension: bool) -> Vec<u8> {
        let mut e = vec![0u8; HEADER];
        let mut put = |o: usize, v: u64| e[o..o + 8].copy_from_slice(&v.to_le_bytes());
        put(0x08, 1000 + pid as u64);
        put(0x18, 2000);
        put(0x20, 3000);
        put(0x28, 40);
        put(0x30, 2);
        put(0x50, pid as u64);
        put(0x58, 4);
        put(0xC8, 5000);
        put(0xE8, 60);
        put(0xF0, 70);
        e[4..8].copy_from_slice(&threads.to_le_bytes());
        e.resize(HEADER + threads as usize * THREAD, 0xEE);
        if extension {
            for v in [600u64, 700, 1, 2, 3, 4, 0, 0] {
                e.extend(v.to_le_bytes());
            }
        }
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let ptr = BASE + (at + e.len()) as u64;
        e[0x38..0x3A].copy_from_slice(&(units.len() as u16).to_le_bytes());
        e[0x40..0x48].copy_from_slice(&ptr.to_le_bytes());
        e.extend(units);
        e.resize(e.len().next_multiple_of(8), 0);
        e
    }

    fn list(extension: bool) -> Vec<u8> {
        let mut buf = entry(0, 10, "app.exe", 3, extension);
        let n = buf.len() as u32;
        buf[0..4].copy_from_slice(&n.to_le_bytes());
        let second = entry(
            buf.len(),
            20,
            r"\Device\X\Чат-with-a-long-name-0123456789.exe",
            1,
            extension,
        );
        buf.extend(second);
        buf
    }

    #[test]
    fn reads_every_entry() {
        let got = parse(&list(true), BASE, DiskSource::AllIo);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0],
            RawProc {
                pid: 10,
                parent: 4,
                created: 3000,
                name: "app.exe".into(),
                cpu_time: 42,
                cycles: 2000,
                private_working_set: 1010,
                commit: 5000,
                read_bytes: 60,
                write_bytes: 70,
            }
        );
        assert_eq!(got[1].name, "Чат-with-a-long-name-0123456789.exe");
    }

    #[test]
    fn physical_disk_bytes_come_from_the_extension() {
        for p in parse(&list(true), BASE, DiskSource::Physical) {
            assert_eq!((p.read_bytes, p.write_bytes), (600, 700));
        }
    }

    #[test]
    fn a_name_is_never_taken_for_the_extension() {
        for p in parse(&list(false), BASE, DiskSource::Physical) {
            assert_eq!((p.read_bytes, p.write_bytes), (0, 0), "{}", p.name);
        }
    }

    #[test]
    fn damaged_buffers_never_panic() {
        let good = list(true);
        for disk in [DiskSource::Physical, DiskSource::AllIo] {
            for n in 0..good.len() {
                parse(&good[..n], BASE, disk);
                parse(&good[..n], BASE + 1000, disk);
            }
            for i in 0..good.len() {
                let mut bad = good.clone();
                bad[i] = 0xFF;
                parse(&bad, BASE, disk);
            }
        }
    }
}
