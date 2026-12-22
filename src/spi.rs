//! Parser for the process list returned by `NtQuerySystemInformation`.
//!
//! One call returns every process with its times, memory and I/O counters.
//! No process is opened, so nothing is ever attached to the measured programs.
//!
//! The parser works on plain bytes with bounds checks; layouts are the 64-bit
//! ones. It is separate from the system call so that it can be tested anywhere.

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

/// Which variant of the list is being parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// `SystemProcessInformation` (class 5): available to everyone.
    Basic,
    /// `SystemFullProcessInformation` (class 148): administrators only. Adds
    /// an extension with the bytes that really reached a disk.
    Full,
}

const HEADER: usize = 0x100;
const EXTENDED_THREAD: usize = 136;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Parses the whole buffer. `base` is the address the buffer had during the
/// call: image names are stored as absolute pointers into the buffer.
pub fn parse(buf: &[u8], base: u64, layout: Layout) -> Vec<RawProc> {
    let mut out = Vec::with_capacity(400);
    let mut at = 0;
    while let Some(entry) = buf.get(at..) {
        let Some(next) = u32_at(entry, 0) else { break };
        let len = if next == 0 {
            entry.len()
        } else {
            (next as usize).min(entry.len())
        };
        let Some(p) = parse_entry(&entry[..len], buf, base, layout) else {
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

fn parse_entry(e: &[u8], buf: &[u8], base: u64, layout: Layout) -> Option<RawProc> {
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
    if layout == Layout::Full {
        let ext = HEADER + threads * EXTENDED_THREAD;
        p.read_bytes = u64_at(e, ext).unwrap_or(0);
        p.write_bytes = u64_at(e, ext + 8).unwrap_or(0);
    }
    Some(p)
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
    fn entry(at: usize, pid: u32, name: &str, threads: u32, layout: Layout) -> Vec<u8> {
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
        match layout {
            Layout::Basic => e.resize(HEADER + threads as usize * 80, 0),
            Layout::Full => {
                e.resize(HEADER + threads as usize * EXTENDED_THREAD, 0);
                e.extend(600u64.to_le_bytes());
                e.extend(700u64.to_le_bytes());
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

    fn list(layout: Layout) -> Vec<u8> {
        let mut buf = entry(0, 10, "app.exe", 3, layout);
        let n = buf.len() as u32;
        buf[0..4].copy_from_slice(&n.to_le_bytes());
        let second = entry(buf.len(), 20, r"\Device\X\Чат.exe", 1, layout);
        buf.extend(second);
        buf
    }

    #[test]
    fn reads_every_entry() {
        let got = parse(&list(Layout::Basic), BASE, Layout::Basic);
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
        assert_eq!(got[1].name, "Чат.exe");
    }

    #[test]
    fn full_layout_uses_the_disk_extension() {
        let got = parse(&list(Layout::Full), BASE, Layout::Full);
        assert_eq!((got[0].read_bytes, got[0].write_bytes), (600, 700));
        assert_eq!((got[1].read_bytes, got[1].write_bytes), (600, 700));
    }

    #[test]
    fn damaged_buffers_never_panic() {
        let good = list(Layout::Full);
        for n in 0..good.len() {
            parse(&good[..n], BASE, Layout::Full);
            parse(&good[..n], BASE + 1000, Layout::Basic);
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] = 0xFF;
            parse(&bad, BASE, Layout::Full);
        }
    }
}
