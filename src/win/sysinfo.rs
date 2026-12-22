//! Machine description for the footer of the report.

use super::util::{from_wide, wide};
use crate::model::{GpuInfo, SystemInfo};
use std::ffi::c_void;
use std::ptr::null_mut;
use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetPhysicallyInstalledSystemMemory, GlobalMemoryStatusEx,
    RelationProcessorCore, IMAGE_FILE_MACHINE_ARM64, MEMORYSTATUSEX,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, IsWow64Process2, ALL_PROCESSOR_GROUPS,
};

pub fn logical_processors() -> u32 {
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

/// The .exe is x64; on ARM it runs emulated, and there the time stamp counter
/// it sees is not the clock the scheduler counts in.
pub fn is_arm() -> bool {
    let (mut process, mut native) = (0, 0);
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) };
    native == IMAGE_FILE_MACHINE_ARM64
}

pub fn system_info(adapters: &[Adapter]) -> SystemInfo {
    SystemInfo {
        os: os_name(),
        cpu: reg_string(
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        )
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default(),
        cores: physical_cores(),
        threads: logical_processors(),
        ram_bytes: installed_ram(),
        gpus: adapters
            .iter()
            .filter(|a| !a.software)
            .map(|a| GpuInfo {
                name: a.name.clone(),
                vram_bytes: a.vram_bytes,
                driver: a.driver.clone(),
            })
            .collect(),
    }
}

/// `Windows 11 Pro 24H2 (build 26100.2605)`
fn os_name() -> String {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = reg_string(KEY, "CurrentBuild").unwrap_or_default();
    let mut name = reg_string(KEY, "ProductName").unwrap_or_else(|| "Windows".into());
    // The registry of Windows 11 still says "Windows 10".
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        name = name.replace("Windows 10", "Windows 11");
    }
    if let Some(v) = reg_string(KEY, "DisplayVersion") {
        name = format!("{name} {v}");
    }
    match reg_u32(KEY, "UBR") {
        Some(ubr) => format!("{name} (build {build}.{ubr})"),
        None => format!("{name} (build {build})"),
    }
}

fn installed_ram() -> u64 {
    unsafe {
        let mut kb = 0;
        if GetPhysicallyInstalledSystemMemory(&mut kb) != 0 && kb > 0 {
            return kb * 1024;
        }
        // Virtual machines do not always describe their memory modules.
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        GlobalMemoryStatusEx(&mut m);
        m.ullTotalPhys
    }
}

fn physical_cores() -> u32 {
    let mut len = 0u32;
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let p = buf
            .as_mut_ptr()
            .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
        if len == 0 || GetLogicalProcessorInformationEx(RelationProcessorCore, p, &mut len) == 0 {
            return 0;
        }
        let (mut at, mut cores) = (0usize, 0);
        while at + 8 <= len as usize {
            // Each record starts with: relationship u32, its size u32.
            let size = *p.cast::<u8>().add(at + 4).cast::<u32>();
            if size == 0 {
                break;
            }
            at += size as usize;
            cores += 1;
        }
        cores
    }
}

fn reg_string(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    let s = from_wide(&buf);
    (status == 0 && !s.is_empty()).then_some(s)
}

fn reg_u32(key: &str, value: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut v).cast(),
            &mut len,
        )
    };
    (status == 0).then_some(v)
}

/// A graphics adapter as DXGI describes it.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub name: String,
    pub vram_bytes: u64,
    pub driver: String,
    /// Low part of the locally unique id, as in the counter instance names.
    pub luid: u32,
    /// "Microsoft Basic Render Driver": the CPU pretending to be a GPU.
    pub software: bool,
}

#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    luid_low: u32,
    luid_high: i32,
    flags: u32,
}

#[link(name = "dxgi")]
extern "system" {
    fn CreateDXGIFactory1(iid: *const GUID, factory: *mut *mut c_void) -> HRESULT;
}

const IID_FACTORY1: GUID = GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387);
const IID_DEVICE: GUID = GUID::from_u128(0x54ec77fa_1377_44e6_8c32_88fd5f44c84c);
const FLAG_SOFTWARE: u32 = 2;
/// "Microsoft Basic Render Driver". Without a video driver it is also listed
/// as the display adapter, and then without the software flag.
const BASIC_RENDER_DRIVER: (u32, u32) = (0x1414, 0x8C);

/// Calls the method with the given index of a COM object. `windows-sys` has
/// no COM interfaces, and three calls are not worth a bigger dependency.
macro_rules! com_call {
    ($obj:expr, $index:expr, fn($($t:ty),*) -> $r:ty, $($arg:expr),*) => {{
        let table = *$obj.cast::<*const *const c_void>();
        let method: unsafe extern "system" fn(*mut c_void, $($t),*) -> $r =
            std::mem::transmute(*table.add($index));
        method($obj, $($arg),*)
    }};
}

const RELEASE: usize = 2;
const FACTORY1_ENUM_ADAPTERS1: usize = 12;
const ADAPTER_CHECK_INTERFACE_SUPPORT: usize = 9;
const ADAPTER1_GET_DESC1: usize = 10;

pub fn adapters() -> Vec<Adapter> {
    let mut out: Vec<Adapter> = Vec::new();
    unsafe {
        let mut factory = null_mut();
        if CreateDXGIFactory1(&IID_FACTORY1, &mut factory) < 0 || factory.is_null() {
            return out;
        }
        for i in 0u32.. {
            let mut adapter: *mut c_void = null_mut();
            let hr = com_call!(
                factory,
                FACTORY1_ENUM_ADAPTERS1,
                fn(u32, *mut *mut c_void) -> HRESULT,
                i,
                &mut adapter
            );
            if hr < 0 || adapter.is_null() {
                break;
            }
            let mut desc: AdapterDesc1 = std::mem::zeroed();
            let hr = com_call!(
                adapter,
                ADAPTER1_GET_DESC1,
                fn(*mut AdapterDesc1) -> HRESULT,
                &mut desc
            );
            let mut version = 0i64;
            let has_version = com_call!(
                adapter,
                ADAPTER_CHECK_INTERFACE_SUPPORT,
                fn(*const GUID, *mut i64) -> HRESULT,
                &IID_DEVICE,
                &mut version
            ) >= 0;
            com_call!(adapter, RELEASE, fn() -> u32,);
            if hr < 0 || out.iter().any(|a| a.luid == desc.luid_low) {
                continue;
            }
            let v = version as u64;
            out.push(Adapter {
                name: from_wide(&desc.description).trim().to_string(),
                vram_bytes: desc.dedicated_video_memory as u64,
                driver: if has_version {
                    format!(
                        "{}.{}.{}.{}",
                        v >> 48,
                        (v >> 32) & 0xFFFF,
                        (v >> 16) & 0xFFFF,
                        v & 0xFFFF
                    )
                } else {
                    String::new()
                },
                luid: desc.luid_low,
                software: desc.flags & FLAG_SOFTWARE != 0
                    || (desc.vendor_id, desc.device_id) == BASIC_RENDER_DRIVER,
            });
        }
        com_call!(factory, RELEASE, fn() -> u32,);
    }
    out
}
