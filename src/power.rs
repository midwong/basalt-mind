//! 功耗估算：GPU 功耗取 SSE hardware.gpus[].power 实测值；CPU / 内存 / 硬盘 /
//! 风扇 / 屏幕等读不到功耗的部件按型号与容量推算（大差不差即可）。
//!
//! 刻意不走 WMI（WMI 查询在部分机器上卡顿、首次调用可阻塞数秒）：
//! - CPU 占用率：GetSystemTimes（kernel32，纯计数器差值，微秒级）
//! - CPU 型号：注册表 HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0
//! - 硬盘数量：GetLogicalDrives 位掩码
//! - 显示器：EnumDisplayMonitors + GetMonitorInfoW（分辨率 → 档位估功耗）

use std::cell::RefCell;
use std::ffi::c_void;

type BOOL = i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> BOOL;
    fn GetLogicalDrives() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayMonitors(
        hdc: *mut c_void,
        clip: *const crate::ffi::RECT,
        cb:
        Option<
            unsafe extern "system" fn(
                hmon: *mut c_void,
                hdc: *mut c_void,
                rect: *const crate::ffi::RECT,
                data: isize,
            ) -> BOOL,
        >,
        data: isize,
    ) -> BOOL;
    fn GetMonitorInfoW(hmon: *mut c_void, info: *mut crate::ffi::MONITORINFO) -> BOOL;
}

// ── 线程本地状态（渲染线程单线程调用） ────────────────────────────

#[derive(Default)]
struct CpuState {
    model: Option<String>,
    tdp: Option<f64>,
    prev_idle: Option<u64>,
    prev_total: Option<u64>,
    smooth_util: f64,
    smooth_w: f64,
}

thread_local! {
    static CPU: RefCell<CpuState> = RefCell::new(CpuState::default());
}

/// 系统级 CPU 占用率（0..1，全核口径）。首次调用无差分基线，按 0 处理。
fn cpu_busy_fraction() -> f64 {
    let mut idle = 0u64;
    let mut kern = 0u64;
    let mut user = 0u64;
    if unsafe { GetSystemTimes(&mut idle, &mut kern, &mut user) } == 0 {
        return 0.0;
    }
    let total = idle.wrapping_add(kern).wrapping_add(user);
    CPU.with(|c| {
        let mut st = c.borrow_mut();
        let f = match (st.prev_idle, st.prev_total) {
            (Some(pi), Some(pt)) if total > pt => {
                let di = idle.saturating_sub(pi);
                let dt = total - pt;
                (1.0 - di as f64 / dt as f64).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        st.prev_idle = Some(idle);
        st.prev_total = Some(total);
        // EMA 平滑：单秒差分噪声大，1Hz 刷新下用 0.6/0.4 收敛
        st.smooth_util = if st.smooth_util <= 0.0 {
            f
        } else {
            0.6 * st.smooth_util + 0.4 * f
        };
        st.smooth_util
    })
}

fn read_cpu_model() -> Option<String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hk = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hk
        .open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .ok()?;
    let name: String = key.get_value("ProcessorNameString").ok()?;
    let name = name.trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

/// 型号后缀修正（K/KF/KS +30W、X/XE/X3D +20W、HX/HK/HQ +15W、U/Y -40W）。
/// 真实 ProcessorNameString 里型号居中（如 "i7-13700K CPU @ 3.40GHz"），
/// 因此扫描「数字 + 后缀字母 + 空格/结尾」的模式，而不是只看串尾。
fn suffix_adj(model: &str) -> f64 {
    let lower = model.to_lowercase();
    if lower.contains("x3d") {
        return 20.0;
    }
    let chars: Vec<char> = lower.chars().collect();
    let n = chars.len();
    const SUFS: [(&str, f64); 11] = [
        ("kf", 30.0),
        ("ks", 30.0),
        ("k", 30.0),
        ("x3d", 20.0),
        ("xe", 20.0),
        ("x", 20.0),
        ("hx", 15.0),
        ("hk", 15.0),
        ("hq", 15.0),
        ("u", -40.0),
        ("y", -40.0),
    ];
    for i in 0..n {
        if !chars[i].is_ascii_digit() || i + 1 >= n {
            continue;
        }
        let rest: String = chars[i + 1..].iter().collect();
        for (suf, adj) in SUFS {
            if rest.starts_with(suf) {
                let after = &rest[suf.len()..];
                if after.is_empty() || after.starts_with(' ') {
                    return adj;
               
                }
            }
        }
    }
    0.0
}
/// 按型号推算 CPU TDP（W）。查不到特征时按中端 65W 兜底。
fn est_tdp(model: &str) -> f64 {
    let m = model.to_lowercase();
    let base = if m.contains("i9")
        || m.contains("ryzen 9")
        || m.contains("threadripper")
        || m.contains("epyc")
    {
        125.0
    } else if m.contains("i7") || m.contains("ryzen 7") || m.contains("xeon") {
        95.0
    } else if m.contains("i5") || m.contains("ryzen 5") {
        75.0
    } else if m.contains("i3")
        || m.contains("ryzen 3")
        || m.contains("athlon")
        || m.contains("celeron")
        || m.contains("pentium")
    {
        45.0
    } else {
        65.0
    };
    (base + suffix_adj(&m)).clamp(15.0, 350.0)
}

fn cpu_tdp() -> f64 {
    CPU.with(|c| {
        let mut st = c.borrow_mut();
        if st.tdp.is_none() {
            let model = st.model.clone().or_else(read_cpu_model);
            st.tdp = Some(est_tdp(model.as_deref().unwrap_or("")));
            st.model = model;
        }
        st.tdp.unwrap_or(65.0)
    })
}

/// CPU 封装功耗估算：空闲功耗 + 占用率 × (满载 - 空闲)，EMA 平滑防抖。
fn cpu_watts(util: f64) -> f64 {
    let tdp = cpu_tdp();
    let idle = 0.08 * tdp + 6.0;
    let full = tdp * 0.9;
    let w = idle + (full - idle) * util.clamp(0.0, 1.0);
    CPU.with(|c| {
        let mut st = c.borrow_mut();
        st.smooth_w = if st.smooth_w <= 0.0 {
            w
        } else {
            0.5 * st.smooth_w + 0.5 * w
        };
        st.smooth_w
    })
}

/// 内存功耗估算：条数未知，按容量折算（DDR4/DDR5 混合口径 ~0.13W/GB + 基础 2W）。
fn ram_watts(ram_total: i64) -> f64 {
    if ram_total > 0 {
        2.0 + 0.13 * ram_total as f64 / 1_073_741_824.0
    } else {
        3.0
    }
}

/// 硬盘功耗估算：GetLogicalDrives 位掩码数盘符，NVMe/SATA 混合按每盘 ~1W。
fn disk_watts() -> f64 {
    let mask = unsafe { GetLogicalDrives() };
    let n = (0..26u32).filter(|i| mask & (1u32 << i) != 0).count();
    if n == 0 {
        0.5
    } else {
        1.0 + 0.7 * (n - 1) as f64
    }
}

/// 单块显示器功耗档位：按物理分辨率像素数估算（1080p≈18W / 1440p≈26W / 4K≈40W）。
fn monitor_watts(pixels: f64) -> f64 {
    if pixels <= 2_300_000.0 {
        18.0
    } else if pixels <= 4_300_000.0 {
        26.0
    } else if pixels <= 9_000_000.0 {
        40.0
    } else {
        60.0
    }
}

struct ScreenAcc {
    total: f64,
}

unsafe extern "system" fn monitor_cb(
    hmon: *mut c_void,
    _hdc: *mut c_void,
    _clip: *const crate::ffi::RECT,
    data: isize,
) -> BOOL {
    let acc = data as *mut ScreenAcc;
    let mut mi = crate::ffi::MONITORINFO {
        cb_size: std::mem::size_of::<crate::ffi::MONITORINFO>() as u32,
        rc_monitor: crate::ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
        rc_work: crate::ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
        flags: 0,
    };
    if GetMonitorInfoW(hmon, &mut mi) != 0 {
        let w = (mi.rc_monitor.r - mi.rc_monitor.l).max(0) as f64;
        let h = (mi.rc_monitor.b - mi.rc_monitor.t).max(0) as f64;
        (*acc).total += monitor_watts(w * h);
    }
    1
}

/// 屏幕功耗估算：枚举所有显示器，按各自分辨率档位求和。
fn screen_watts() -> f64 {
    let mut acc = ScreenAcc { total: 0.0 };
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(monitor_cb),
            &mut acc as *mut ScreenAcc as isize,
        );
    }
    acc.total
}

// ── 对外接口 ──────────────────────────────────────────────────────

pub struct PowerInfo {
    /// CPU 封装功耗（估算，W）
    pub cpu_w: f64,
    /// 整机功耗（GPU 实测 + CPU/内存/硬盘/风扇/屏幕估算，W）；GPU 功耗缺失时为 None
    pub total_w: Option<f64>,
}

/// gpu_w：SSE 实测 GPU 功耗合计（None = 拿不到）；ram_total：系统内存字节数。
pub fn estimate(gpu_w: Option<f64>, ram_total: i64) -> PowerInfo {
    let util = cpu_busy_fraction();
    let cpu_w = cpu_watts(util);
    // 主板/芯片组/风扇/VRM 损耗等杂项：固定按 8W 估
    let misc_w = 8.0;
    let others = ram_watts(ram_total) + disk_watts() + misc_w + screen_watts();
    let total_w = gpu_w.map(|g| g + cpu_w + others);
    PowerInfo { cpu_w, total_w }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tdp_by_model() {
        assert!((est_tdp("Intel(R) Core(TM) i7-13700K CPU @ 3.40GHz") - 125.0).abs() < 0.1);
        assert!((est_tdp("AMD Ryzen 9 9950X3D 16-Core Processor") - 145.0).abs() < 0.1);
        assert!((est_tdp("Intel(R) Core(TM) i5-13500") - 75.0).abs() < 0.1);
        assert!((est_tdp("AMD Ryzen 7 6800U with Radeon Graphics") - 55.0).abs() < 0.1);
    }

    #[test]
    fn monitor_power_tiers() {
        assert!((monitor_watts(1920.0 * 1080.0) - 18.0).abs() < 0.1);
        assert!((monitor_watts(2560.0 * 1440.0) - 26.0).abs() < 0.1);
        assert!((monitor_watts(3840.0 * 2160.0) - 40.0).abs() < 0.1);
    }
}
