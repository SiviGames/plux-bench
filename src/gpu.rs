//! Instance names of the Windows "GPU Engine" and "GPU Process Memory" counters:
//! `pid_4242_luid_0x00000000_0x0000C2A4_phys_0_eng_3_engtype_VideoDecode`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instance {
    pub pid: u32,
    /// Low part of the adapter's locally unique id.
    pub adapter: u32,
    /// The same for every process that uses the same engine.
    pub engine: u64,
}

pub fn parse_instance(name: &str) -> Option<Instance> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once("_luid_0x")?;
    let mut parts = rest.split('_');
    parts.next()?; // high part of the id
    let adapter = u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok()?;
    let mut number_after = |key: &str| {
        if parts.next() != Some(key) {
            return None;
        }
        parts.next()?.parse::<u16>().ok()
    };
    let phys = number_after("phys")?;
    let eng = number_after("eng").unwrap_or(0);
    Some(Instance {
        pid: pid.parse().ok()?,
        adapter,
        engine: (u64::from(adapter) << 32) | (u64::from(phys) << 16) | u64::from(eng),
    })
}

/// Adapter of an instance of "GPU Adapter Memory": `luid_0x..._0x..._phys_0`.
pub fn parse_adapter(name: &str) -> Option<u32> {
    let id = name.strip_prefix("luid_0x")?.split('_').nth(1)?;
    u32::from_str_radix(id.strip_prefix("0x")?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_and_memory_instances() {
        let a = parse_instance("pid_42_luid_0x00000000_0x0000C2A4_phys_0_eng_3_engtype_3D");
        let b = parse_instance("pid_7_luid_0x00000000_0x0000C2A4_phys_0_eng_3_engtype_3D");
        let c = parse_instance("pid_7_luid_0x00000000_0x0000C2A4_phys_0_eng_4_engtype_Copy");
        let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
        assert_eq!((a.pid, a.adapter), (42, 0xC2A4));
        assert_eq!(a.engine, b.engine);
        assert_ne!(b.engine, c.engine);
        let m = parse_instance("pid_42_luid_0x00000000_0x0000C2A4_phys_0").unwrap();
        assert_eq!(m.pid, 42);
        assert_eq!(
            parse_adapter("luid_0x00000000_0x0000C2A4_phys_0"),
            Some(0xC2A4)
        );
        assert_eq!(parse_adapter("_Total"), None);
    }

    #[test]
    fn strange_names_are_ignored() {
        for bad in [
            "",
            "_Total",
            "pid_",
            "pid_x_luid_0x0_0x1_phys_0",
            "pid_1_luid_0x0",
        ] {
            assert!(parse_instance(bad).is_none(), "{bad}");
        }
    }
}
