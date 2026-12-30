#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::TimeZone;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{Color, Timer, TimerMode};

slint::include_modules!();

mod sse;
mod settings;
mod state;
mod chart;
mod launcher;
mod power;
mod i18n;

use sse::StreamMsg;
use settings::Settings;

/// 应用图标（build.rs 生成；托盘/窗口图标与 exe 资源共用同一份）
const ICON_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/basalt.ico"));

// ── Win32 FFI（手写，签名稳定，不依赖 windows crate） ─────────────

pub(crate) mod ffi {
    use std::ffi::c_void;

    pub type WNDPROC = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

    #[repr(C)]
    pub struct RECT {
        pub l: i32,
        pub t: i32,
        pub r: i32,
        pub b: i32,
    }

    #[repr(C)]
    pub struct POINT {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    pub struct MONITORINFO {
        pub cb_size: u32,
        pub rc_monitor: RECT,
        pub rc_work: RECT,
        pub flags: u32,
    }

    #[repr(C)]
    pub struct MSG {
        pub hwnd: *mut c_void,
        pub message: u32,
        pub w_param: usize,
        pub l_param: isize,
        pub time: u32,
        pub pt: POINT,
        pub l_private: u32,
    }

    #[repr(C)]
    pub struct WNDCLASSEXW {
        pub cb_size: u32,
        pub style: u32,
        pub lpfn_wnd_proc: WNDPROC,
        pub cb_cls_extra: i32,
        pub cb_wnd_extra: i32,
        pub h_instance: *mut c_void,
        pub h_icon: *mut c_void,
        pub h_cursor: *mut c_void,
        pub h_br_background: *mut c_void,
        pub lpsz_menu_name: *const u16,
        pub lpsz_class_name: *const u16,
        pub h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    pub struct NOTIFYICONDATAW {
        pub cb_size: u32,
        pub hwnd: *mut c_void,
        pub uid: u32,
        pub flags: u32,
        pub callback_msg: u32,
        pub hicon: *mut c_void,
        pub sz_tip: [u16; 128],
        pub dw_state: u32,
        pub dw_state_mask: u32,
        pub sz_info: [u16; 256],
        pub timeout_or_version: u32,
        pub sz_info_title: [u16; 64],
        pub dw_info_flags: u32,
        pub guid_item: [u32; 4],
        pub h_balloon_icon: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn RegisterClassExW(lp_wc: *const WNDCLASSEXW) -> u16;
        pub fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            window: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: *mut c_void,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *const c_void,
        ) -> *mut c_void;
        pub fn DestroyWindow(hwnd: *mut c_void) -> i32;
        pub fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize;
        pub fn GetMessageW(msg: *mut MSG, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        pub fn TranslateMessage(msg: *const MSG) -> i32;
        pub fn DispatchMessageW(msg: *const MSG) -> isize;
        pub fn SetWindowPos(
            hwnd: *mut c_void,
            after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        pub fn LoadImageW(
            inst: *mut c_void,
            name: *const u16,
            type_: u32,
            cx: i32,
            cy: i32,
            load: u32,
        ) -> *mut c_void;
        pub fn CreatePopupMenu() -> *mut c_void;
        pub fn AppendMenuW(h_menu: *mut c_void, flags: u32, id: usize, item: *const u16) -> i32;
        pub fn TrackPopupMenu(
            h_menu: *mut c_void,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: *mut c_void,
            rect: *const c_void,
        ) -> i32;
        pub fn DestroyMenu(h_menu: *mut c_void) -> i32;
        pub fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        pub fn GetCursorPos(pt: *mut POINT) -> i32;
        pub fn GetWindowRect(hwnd: *mut c_void, rect: *mut RECT) -> i32;
        pub fn GetAsyncKeyState(vkey: i32) -> i16;
        pub fn GetWindowLongW(hwnd: *mut c_void, idx: i32) -> i32;
        pub fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
        pub fn SendMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize;
        pub fn PostMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> i32;
        pub fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        pub fn MonitorFromWindow(hwnd: *mut c_void, flags: u32) -> *mut c_void;
        pub fn MonitorFromPoint(pt: POINT, flags: u32) -> *mut c_void;
        pub fn GetMonitorInfoW(hmonitor: *mut c_void, info: *mut MONITORINFO) -> i32;
        pub fn GetSystemMetrics(index: i32) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn Shell_NotifyIconW(msg: u32, data: *const NOTIFYICONDATAW) -> i32;
        // 模型名链接：用系统默认浏览器打开服务地址（verb="open" + http(s) URL）
        pub fn ShellExecuteW(
            hwnd: *mut c_void,
            verb: *const u16,
            file: *const u16,
            params: *const u16,
            directory: *const u16,
            show_cmd: i32,
        ) -> isize;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        pub fn CreateMutexW(attrs: *const c_void, owned: i32, name: *const u16) -> *mut c_void;
        pub fn GetLastError() -> u32;
        // 启动脚本管理：查询子进程是否存活（launcher.rs）
        pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        pub fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        // 文件选择对话框（启动脚本「选择」按钮）
        pub fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
    }

    /// OPENFILENAMEW（x64）。repr(C) 自动处理对齐填充；字段顺序须与 C 声明一致。
    /// lStructSize 必须填 size_of::<OPENFILENAMEW>()，API 据此识别结构版本。
    #[repr(C)]
    pub struct OPENFILENAMEW {
        pub l_struct_size: u32,             // DWORD
        pub hwnd_owner: *mut c_void,        // HWND
        pub h_instance: *mut c_void,        // HINSTANCE
        pub lpstr_filter: *const u16,       // LPCWSTR（描述\0模式\0…\0\0）
        pub lpstr_custom_filter: *mut u16,  // LPWSTR
        pub n_max_cust_filter: u32,         // DWORD
        pub n_filter_index: u32,            // DWORD
        pub lpstr_file: *mut u16,           // LPWSTR（回填选中路径）
        pub n_max_file: u32,                // DWORD
        pub lpstr_file_title: *mut u16,     // LPWSTR
        pub n_max_file_title: u32,          // DWORD
        pub lpstr_initial_dir: *const u16,  // LPCWSTR
        pub lpstr_title: *const u16,        // LPCWSTR
        pub flags: u32,                     // DWORD
        pub n_file_offset: u16,             // WORD
        pub n_file_extension: u16,          // WORD
        pub lpstr_def_ext: *const u16,      // LPCWSTR
        pub l_cust_data: u32,               // LCID（DWORD）
        pub lpfn_hook: *mut c_void,         // LPOFNHOOKPROC
        pub lp_template_name: *const u16,   // LPCTSTR
        pub pv_reserved: *mut c_void,       // void*
        pub dw_reserved: u32,               // DWORD
        pub flags_ex: u32,                  // DWORD
    }
}

// Win32 常量
const WM_TRAY: u32 = 0x8001; // WM_APP + 1
const WM_UPDATE_TIP: u32 = 0x8002; // WM_APP + 2：更新托盘悬浮提示
const WM_EXIT_WAKE: u32 = 0x8003; // WM_APP + 3：唤醒托盘线程退出
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const MF_STRING: u32 = 0x0000;
const MF_CHECKED: u32 = 0x0008;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x00000100;
const HWND_MESSAGE: isize = -3;
const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x0010;
const LR_DEFAULTSIZE: u32 = 0x0040;
const ERROR_ALREADY_EXISTS: u32 = 183;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
const SW_SHOWNORMAL: i32 = 1; // ShellExecuteW 显示方式：正常窗口
// GetSystemMetrics 虚拟屏幕索引（多屏合并后的总桌面区域）
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;

const ID_SHOW: usize = 101;
const ID_TOP: usize = 102;
const ID_AUTO: usize = 103;
const ID_EXIT: usize = 104;

fn w16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ── 全局状态（跨线程） ─────────────────────────────────────────────

static TRAY_TX: std::sync::OnceLock<Sender<TrayMsg>> = std::sync::OnceLock::new();
static TOPMOST_FLAG: AtomicBool = AtomicBool::new(true);
static AUTOSTART_FLAG: AtomicBool = AtomicBool::new(true);
static EXIT_FLAG: AtomicBool = AtomicBool::new(false);
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_TIP: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
static DRAG_ACTIVE: AtomicBool = AtomicBool::new(false);
static GRAB_DX: AtomicI64 = AtomicI64::new(0);
static GRAB_DY: AtomicI64 = AtomicI64::new(0);
// 拖动起点窗口左上角（用于区分“单击”与“真拖动”）
static DRAG_START_X: AtomicI64 = AtomicI64::new(0);
static DRAG_START_Y: AtomicI64 = AtomicI64::new(0);
// 上一次“单击”松手时刻（ms），在拖拽定时器里据此识别双击
static LAST_CLICK_MS: AtomicU64 = AtomicU64::new(0);
// 小球状态
static BALL_MODE: AtomicBool = AtomicBool::new(false);
// 连接状态（链路图动画）：0=未连接 1=连接中 2=已连接
static CONN_STATE: AtomicUsize = AtomicUsize::new(1);
// 连接状态最近一次变更的时间戳（ms），供已连接一次性淡入使用
static CONN_SINCE: AtomicU64 = AtomicU64::new(0);
// 上次绘制的 (状态, 量化相位)——静态状态相位不变时跳过重绘
static LAST_CONN_KEY: AtomicU64 = AtomicU64::new(u64::MAX);
// 连接中流动点循环周期（ms）/ 已连接一次性淡入时长（ms）
const CONN_LOOP_MS: u64 = 1200;
const CONN_FADE_MS: u64 = 400;
// 空闲降帧宽限期（毫秒）：引擎连续空闲超过该时长才把动画降到「静止」省 CPU。
// 设宽限期的原因：agent 执行耗时命令（编译/测试等）时推理引擎也会空闲，但任务
// 仍在进行，不应立刻降帧；忙时则无宽限期、立即恢复 30fps。60s 可覆盖多数命令间隙。
const IDLE_GRACE_MS: u64 = 60_000;

// 小球直径（逻辑像素，与 ui/app.slint 的 ball-d 一致）
const BALL_D: f32 = 60.0;
// 两次单击间隔小于该值（ms）视为双击
const DBL_CLICK_MS: u64 = 500;

// 当前是否忙（供 200ms 定时器重绘趋势图取色）
static BUSY_FLAG: AtomicBool = AtomicBool::new(false);

/// 当前时间（ms），仅用于双击间隔比较
fn now_ms() -> u64 {
    std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64
}

enum TrayMsg {
    ShowHide,
    ToggleTopmost,
    ToggleAutostart,
    Exit,
}

// 窗口高度常量（与 ui/app.slint 的行高对应）
const H_EXPANDED: f32 = 360.0; // 贴合内容高度（标题+模型两行+状态+大数字+趋势图+圆环+显存/GPU/CPU/整机功耗+日志+底栏），避免底部留白
const H_COLLAPSED: f32 = 58.0;
const H_SETTINGS: f32 = 352.0; // 标题34 + 设置面板294（含语言选项卡行） + 边距24
const W_WINDOW: f32 = 356.0;

/// Basalt 主题橙色（web 版 --accent: #FF7A3D）
fn accent() -> Color {
    color(255, 122, 61)
}
/// 空闲时的白色数字（web 版 --fg 同款白）
fn idle_fg() -> Color {
    color(237, 237, 242)
}

fn color(r: u8, g: u8, b: u8) -> Color {
    Color::from_argb_u8(255, r, g, b)
}

fn get_hwnd(win: &slint::Window) -> isize {
    let sh = win.window_handle(); // 需要 slint 的 raw-window-handle-06 特性
    if let Ok(rwh) = sh.window_handle() {
        if let RawWindowHandle::Win32(h) = rwh.as_raw() {
            if h.hwnd.get() != 0 {
                return h.hwnd.get();
            }
        }
    }
    // winit 后端拿不到句柄时兵底：按窗口标题找（winit 默认用 exe 名做标题）
    unsafe {
        ffi::FindWindowW(std::ptr::null(), w16("basalt_mind_rs").as_ptr()) as isize
    }
}

/// 窗口是否真的可见。
/// 注意：Slint 的 is_visible() 只表示组件是否注册（hide/show 生命周期），
/// 用 winit 原生 hide 隐藏后它仍返回 true，所以必须查 Win32 真实状态。
fn window_visible() -> bool {
    let h = MAIN_HWND.load(Ordering::Relaxed);
    h != 0 && unsafe { ffi::IsWindowVisible(h as *mut c_void) != 0 }
}

// 去边框交给 ui/app.slint 的 `no-frame: true`（winit 记录装饰状态，
// show/hide 重新应用样式时不会把标题栏加回来），不再手工改 GWL_STYLE。

fn set_topmost(hwnd: isize, on: bool) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let r = ffi::SetWindowPos(
            hwnd as *mut c_void,
            if on { HWND_TOPMOST } else { HWND_NOTOPMOST } as *mut c_void,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        dlog(&format!(
            "set_topmost on={on} ret={r} ex={:08x}",
            ffi::GetWindowLongW(hwnd as *mut c_void, -20) as u32 // GWL_EXSTYLE
        ));
    }
}

fn apply_size(ui: &MainWindow, show_settings: bool) {
    if BALL_MODE.load(Ordering::Relaxed) {
        return; // 小球态尺寸由贴边逻辑接管，不重设窗口
    }
    let scale = ui.window().scale_factor();
    let h_log = if show_settings {
        H_SETTINGS
    } else if ui.get_collapsed() {
        H_COLLAPSED
    } else {
        H_EXPANDED
    };
    let w = (W_WINDOW * scale) as i32;
    let h = (h_log * scale) as i32;
    ui.set_card_h(h_log - 24.0);
    dlog(&format!("apply_size {w}x{h} card_h={}", ui.get_card_h()));
    let hwnd = MAIN_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return; // 窗口未就绪，首 tick 会补一次
    }
    unsafe {
        ffi::SetWindowPos(
            hwnd as *mut c_void,
            std::ptr::null_mut(),
            0,
            0,
            w,
            h,
            0x0004 | SWP_NOMOVE | SWP_NOACTIVATE,
        ); // NOZORDER | NOMOVE | NOACTIVATE
    }
}

fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < lo { lo } else { v.clamp(lo, hi) }
}

/// 窗口所在显示器的工作区（扣除任务栏等），物理像素。多屏时跟随窗口就近的显示器。
fn get_work_area(hwnd: isize) -> Option<ffi::RECT> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let mon = ffi::MonitorFromWindow(hwnd as *mut c_void, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut mi = ffi::MONITORINFO {
            cb_size: std::mem::size_of::<ffi::MONITORINFO>() as u32,
            rc_monitor: ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
            rc_work: ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
            flags: 0,
        };
        if ffi::GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        Some(mi.rc_work)
    }
}

/// 虚拟屏幕矩形（所有显示器合并，物理像素）
fn virtual_screen() -> ffi::RECT {
    unsafe {
        let l = ffi::GetSystemMetrics(SM_XVIRTUALSCREEN);
        let t = ffi::GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = ffi::GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = ffi::GetSystemMetrics(SM_CYVIRTUALSCREEN);
        ffi::RECT { l, t, r: l + w, b: t + h }
    }
}

/// 窗口矩形是否至少有可操作部分落在虚拟屏幕内。
/// 隐藏/最小化窗口在 Win32 下的坐标是 (-32000,-32000)，绝不能被当成有效位置持久化或恢复。
fn rect_on_screen(x: i32, y: i32, w: i32, h: i32) -> bool {
    if w <= 0 || h <= 0 {
        return false;
    }
    let vs = virtual_screen();
    let ox = (x.saturating_add(w).min(vs.r) - x.max(vs.l)).max(0);
    let oy = (y.saturating_add(h).min(vs.b) - y.max(vs.t)).max(0);
    ox >= w.min(40) && oy >= h.min(20)
}

/// 启动时校验 settings 里持久化的位置（尺寸未知，按窗口大致尺寸校验）
fn saved_pos_valid(x: i32, y: i32) -> bool {
    rect_on_screen(x, y, W_WINDOW as i32, H_EXPANDED as i32)
}

/// 主显示器工作区
fn primary_work_area() -> Option<ffi::RECT> {
    unsafe {
        let mon = ffi::MonitorFromPoint(
            ffi::POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        );
        if mon.is_null() {
            return None;
        }
        let mut mi = ffi::MONITORINFO {
            cb_size: std::mem::size_of::<ffi::MONITORINFO>() as u32,
            rc_monitor: ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
            rc_work: ffi::RECT { l: 0, t: 0, r: 0, b: 0 },
            flags: 0,
        };
        if ffi::GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        Some(mi.rc_work)
    }
}

/// 窗口若完全在屏幕外（脏位置 / 显示器被拔掉），拉回主显示器工作区右上角
fn ensure_on_screen(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let mut r = ffi::RECT { l: 0, t: 0, r: 0, b: 0 };
        if ffi::GetWindowRect(hwnd as *mut c_void, &mut r) == 0 {
            return;
        }
        let w = r.r - r.l;
        let h = r.b - r.t;
        if rect_on_screen(r.l, r.t, w, h) {
            return;
        }
        let work = get_work_area(hwnd)
            .or_else(primary_work_area)
            .unwrap_or(ffi::RECT { l: 0, t: 0, r: 1280, b: 720 });
        let x = clamp_i32(work.r - w - 16, work.l, work.r - w);
        let y = clamp_i32(work.t + 16, work.t, work.b - h);
        ffi::SetWindowPos(
            hwnd as *mut c_void,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | 0x0004 | SWP_NOACTIVATE, // NOSIZE | NOZORDER | NOACTIVATE
        );
        dlog(&format!(
            "ensure_on_screen: moved from ({},{}) to ({x},{y})",
            r.l, r.t
        ));
    }
}

/// 持久化窗口位置：仅在窗口真实可见且位置在屏幕内时写入，
/// 避免隐藏态（坐标 -32000）或离屏位置被保存，导致下次启动窗口“消失”。
fn persist_window_pos(s: &mut Settings) {
    let h = MAIN_HWND.load(Ordering::Relaxed);
    if h == 0 || !window_visible() {
        return;
    }
    unsafe {
        let mut r = ffi::RECT { l: 0, t: 0, r: 0, b: 0 };
        if ffi::GetWindowRect(h as *mut c_void, &mut r) == 0 {
            return;
        }
        if rect_on_screen(r.l, r.t, r.r - r.l, r.b - r.t) {
            s.left = Some(r.l);
            s.top = Some(r.t);
        }
    }
}

/// 诊断日志（%TEMP%\basaltmind_rs.log）
fn dlog(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("basaltmind_rs.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(
            f,
            "{} {}",
            chrono::Local::now().format("%H:%M:%S%.3f"),
            msg
        );
    }
}

fn start_streams(cfg: &Settings, tx: &Sender<StreamMsg>, stops: &mut Vec<Arc<AtomicBool>>) {
    for s in stops.drain(..) {
        s.store(true, Ordering::Relaxed);
    }
    for is_logs in [false, true] {
        let stop = Arc::new(AtomicBool::new(false));
        sse::spawn(
            cfg.base_url.clone(),
            cfg.api_key.clone(),
            tx.clone(),
            is_logs,
            stop.clone(),
        );
        stops.push(stop);
    }
}

// ── 日志 / 状态渲染 ────────────────────────────────────────────────

/// 剥掉引擎日志自带的 "12-13 00:03:40 " 前缀
fn strip_log_ts(msg: &str) -> String {
    let b = msg.as_bytes();
    let ok = b.len() > 15
        && b[..2].iter().all(|c| c.is_ascii_digit())
        && b[2] == b'-'
        && b[3..5].iter().all(|c| c.is_ascii_digit())
        && b[5] == b' '
        && b[6..8].iter().all(|c| c.is_ascii_digit())
        && b[8] == b':'
        && b[9..11].iter().all(|c| c.is_ascii_digit())
        && b[11] == b':'
        && b[12..14].iter().all(|c| c.is_ascii_digit())
        && b[14] == b' ';
    if ok {
        msg[15..].to_string()
    } else {
        msg.to_string()
    }
}

fn handle_logs(data: &str, ui: &MainWindow, last_log_id: &mut i64) {
    let Ok(payload) = serde_json::from_str::<state::LogsPayload>(data) else {
        return;
    };
    for ln in payload.lines {
        if ln.id <= *last_log_id {
            continue;
        }
        *last_log_id = ln.id;
        if ln.msg.starts_with("live |") {
            continue; // 每秒心跳太吵
        }
        let msg = strip_log_ts(&ln.msg);
        let time = chrono::Local
            .timestamp_opt(ln.t as i64, 0)
            .single()
            .map(|d| d.format("%H:%M:%S").to_string())
            .unwrap_or_default();
        ui.set_log_text(format!("{time}  {msg}").into());
        ui.set_log_color(match ln.lvl.as_str() {
            "error" => color(255, 107, 107),
            "warn" => color(229, 165, 74),
            _ => color(119, 119, 127),
        });
    }
}

/// 重绘 decode 趋势图（CPU 光栅化，只占一张小位图）。phase 驱动末端光点呼吸，
/// now 驱动时间轴匀速左移滚动（见 chart::build）。
fn update_chart(ui: &MainWindow, busy: bool, now: u64) {
    let scale = ui.window().scale_factor();
    let w = (((W_WINDOW - 24.0) - 28.0) * scale).round() as u32;
    let h = (46.0 * scale).round() as u32;
    if w < 4 || h < 8 {
        return;
    }
    let phase = ((now % 1500) as f32) / 1500.0;
    let accent = if busy { (255, 122, 61) } else { (150, 160, 190) };
    let rgba = chart::build(w, h, phase, accent, now);
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, w, h);
    ui.set_decode_chart(slint::Image::from_rgba8(buf));
}

/// 连接状态链路图动画：左节点—连接线—右节点（三态同构）。
/// 未连接=中性灰空心端点+断线静止；连接中=品牌蓝虚线+流动点循环；
/// 已连接=成功绿实线+实心端点，一次性淡入后静止。辅助文本与颜色随状态。
fn update_conn_icon(ui: &MainWindow) {
    let state = CONN_STATE.load(Ordering::Relaxed);
    let now = now_ms();
    let (phase, label, col) = match state {
        1 => (
            ((now % CONN_LOOP_MS) as f32) / CONN_LOOP_MS as f32,
            i18n::t().conn_connecting.to_string(),
            color(47, 111, 237),
        ), // #2F6FED 品牌蓝
        2 => {
            let since = now.saturating_sub(CONN_SINCE.load(Ordering::Relaxed));
            (
                ((since as f32) / CONN_FADE_MS as f32).min(1.0),
                i18n::t().conn_connected.to_string(),
                color(31, 157, 85),
            )
        } // #1F9D55 成功绿
        _ => (0.0, i18n::t().conn_disconnected.to_string(), color(138, 143, 152)), // #8A8F98 中性灰
    };
    // 静态状态相位不变时跳过重绘（未连接、已连接淡入完成）
    let key = (state as u64) << 16 | ((phase * 200.0).round() as u64);
    if LAST_CONN_KEY.load(Ordering::Relaxed) == key {
        return;
    }
    LAST_CONN_KEY.store(key, Ordering::Relaxed);

    let scale = ui.window().scale_factor();
    let cw = (28.0 * scale).round() as u32;
    let ch = (26.0 * scale).round() as u32;
    let lh = (12.0 * scale).round() as u32;
    let rgba = chart::build_link(cw, ch, lh, state as u32, phase);
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, cw, ch);
    ui.set_conn_img(slint::Image::from_rgba8(buf));
    ui.set_conn_text(label.into());
    ui.set_conn_color(col);
}

fn render_state(data: &str, ui: &MainWindow, last_request: &mut Option<state::RequestInfo>) {
    let Ok(snap) = serde_json::from_str::<state::StateSnapshot>(data) else {
        return;
    };

    if let Some(r0) = snap.requests.first() {
        if last_request.as_ref().map(|r| r.id.as_str()) != Some(r0.id.as_str()) {
            *last_request = Some(r0.clone());
        }
    }
    let last = last_request.clone();

    let busy = snap
        .live
        .state
        .as_deref()
        .map(|s| s != "idle")
        .unwrap_or(false)
        || snap.slots.iter().any(|s| s.is_processing);

    let has_model = !snap.engine.model.is_empty();
    ui.set_model_text(
        if has_model {
            snap.engine.model.clone()
        } else {
            i18n::t().no_model.to_string()
        }
        .into(),
    );
    let mut meta = Vec::new();
    if has_model && !snap.engine.quant.is_empty() {
        meta.push(snap.engine.quant.clone());
    }
    ui.set_quant_text(meta.join(" · ").into());

    // 引擎版本（新版 Basalt 网页 API 的 engine.version，标题栏展示；空 = 隐藏）
    ui.set_engine_version(snap.engine.version.trim().to_string().into());

    // 模型行附加标识：输入模态徽章 + 投机解码参数。
    // 优先用 models[] 中当前加载模型（id 匹配 engine.model）的 architecture.input_modalities
    //（如 ["text", "image"]）；缺失时按模型名猜测兑底
    let arch_mods = snap
        .models
        .iter()
        .find(|m| m.id == snap.engine.model)
        .or_else(|| snap.models.first())
        .map(|m| m.architecture.input_modalities.clone())
        .unwrap_or_default();
    let mods: Vec<String> = if !arch_mods.is_empty() {
        arch_mods
    } else {
        let m_lower = snap.engine.model.to_lowercase();
        let mut v = vec!["text".to_string()];
        if m_lower.contains("vl")
            || m_lower.contains("vision")
            || m_lower.contains("omni")
            || m_lower.contains("image")
            || m_lower.contains("audio")
        {
            v.push("image".to_string());
        }
        v
    };
    let tags: Vec<ModalityTag> = mods
        .iter()
        .map(|m| ModalityTag {
            label: m.clone().into(),
            color: match m.as_str() {
                "image" => color(122, 222, 160),
                "audio" => color(255, 150, 80),
                _ => color(132, 160, 222),
            },
        })
        .collect();
    ui.set_modality_tags(slint::ModelRc::from(tags.as_slice()));
    let spec_text = if snap.engine.spec > 0 || snap.engine.lookup > 0 {
        format!("spec {} · lk {}", snap.engine.spec, snap.engine.lookup)
    } else {
        String::new()
    };
    ui.set_spec_text(spec_text.into());

    let status = if busy {
        let mut t = i18n::t().generating.to_string();
        if let Some(p) = &snap.live.phase {
            if !p.is_empty() {
                t.push_str(&format!(" · {p}"));
            }
        }
        if snap.live.queued > 0 {
            t.push_str(&format!(" · {}", i18n::t().queued.replace("{}", &snap.live.queued.to_string())));
        }
        t
    } else if snap.live.queued > 0 {
        i18n::t().queued.replace("{}", &snap.live.queued.to_string())
    } else {
        i18n::t().idle.to_string()
    };
    ui.set_status_text(status.clone().into());
    ui.set_status_color(if busy {
        accent()
    } else {
        color(132, 132, 143)
    });

    let decode = snap
        .live
        .tok_s
        .filter(|v| *v > 0.0)
        .or_else(|| last.as_ref().map(|r| r.decode_tok_s));
    // decode 数字按刷新频率实时直写真实值（无缓动、无延迟）
    let decode_text = match decode {
        Some(v) => format!("{:.1}", v),
        None => "-".to_string(),
    };
    ui.set_decode_text(decode_text.clone().into());
    ui.set_collapsed_decode(decode_text.into());
    ui.set_decode_hint(
        if decode.is_none() {
            "decode t/s".to_string()
        } else if snap.live.tok_s.map(|v| v > 0.0).unwrap_or(false) {
            format!("decode t/s · {}", i18n::t().live)
        } else {
            format!("decode t/s · {}", i18n::t().last)
        }
        .into(),
    );
    // Basalt 主题：无任务白色，有任务橙色
    ui.set_decode_color(if busy { accent() } else { idle_fg() });
    ui.set_prefill_color(if busy { accent() } else { idle_fg() });

    // 趋势图：推入原始采样（带时间戳，时间轴定位、匀速滚动由真实时间驱动）
    BUSY_FLAG.store(busy, Ordering::Relaxed);
    chart::push(decode.map(|v| v as f32).unwrap_or(0.0), now_ms());

    let prefill = snap
        .live
        .prefill_tok_s_mean
        .filter(|v| *v > 0.0)
        .or_else(|| last.as_ref().and_then(state::compute_prefill));
    // prefill 数字按刷新频率实时直写真实值（无缓动、无延迟）
    let prefill_text = match prefill {
        Some(v) => format!("{:.0}", v),
        None => "-".to_string(),
    };
    ui.set_prefill_text(prefill_text.clone().into());
    ui.set_collapsed_prefill(prefill_text.into());
    ui.set_prefill_hint(
        if prefill.is_none() {
            "prefill t/s".to_string()
        } else if snap
            .live
            .prefill_tok_s_mean
            .map(|v| v > 0.0)
            .unwrap_or(false)
        {
            format!("prefill t/s · {}", i18n::t().live)
        } else {
            format!("prefill t/s · {}", i18n::t().last_new_token)
        }
        .into(),
    );

    let slot = snap.slots.iter().max_by_key(|s| s.ctx_used);
    // 上下文圆环：比例 + 中心文字（used/total 换行 百分比）。弧段为热度渐变，越满越暖
    let ctx_frac = match slot.filter(|s| s.n_ctx > 0) {
        Some(s) => (s.ctx_used as f64 / s.n_ctx as f64).clamp(0.0, 1.0) as f32,
        None => 0.0,
    };
    // 中心百分比文字颜色 = 占用对应的热度色（与圆环弧渐变共用色标）
    let ctx_col = chart::usage_heat(ctx_frac);
    match slot.filter(|s| s.n_ctx > 0) {
        Some(s) => {
            // 圆环中心空间有限，用整数 K/M 紧凑显示 used/total
            let ck = |v: i64| -> String {
                if v >= 1_000_000 {
                    format!("{:.1}M", v as f64 / 1_000_000.0).replace(".0M", "M")
                } else if v >= 1_000 {
                    format!("{}K", (v as f64 / 1000.0).round() as i64)
                } else {
                    v.to_string()
                }
            };
            ui.set_ctx_line1(format!("{}/{}", ck(s.ctx_used), ck(s.n_ctx)).into());
            ui.set_ctx_line2(
                format!("{:.0}%", 100.0 * s.ctx_used as f64 / s.n_ctx as f64).into(),
            );
        }
        None => {
            ui.set_ctx_line1("-".into());
            ui.set_ctx_line2("".into());
        }
    }
    ui.set_ctx_color(color(ctx_col.0, ctx_col.1, ctx_col.2));
    // 圆环弧按刷新频率直写真实比例实时重绘（无缓动）；中心文字同为 1Hz 精确值
    {
        let scale = ui.window().scale_factor();
        let rw = (64.0 * scale).round() as u32;
        let rh = (64.0 * scale).round() as u32;
        let rgba = chart::build_ring(rw, rh, ctx_frac);
        let buf =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, rw, rh);
        ui.set_ctx_ring(slint::Image::from_rgba8(buf));
    }

    // 显存/内存：占用/总共（显存取首块 GPU 显存，内存为系统 RAM）
    let (vram, ram) = match &snap.hardware {
        Some(hw) if !hw.gpus.is_empty() && hw.gpus[0].mem_total > 0 => (
            format!(
                "{}/{}",
                state::gb(hw.gpus[0].mem_used),
                state::gb(hw.gpus[0].mem_total)
            ),
            if hw.ram_total > 0 {
                format!("{}/{}", state::gb(hw.ram_used), state::gb(hw.ram_total))
            } else {
                "-".to_string()
            },
        ),
        _ => ("-".to_string(), "-".to_string()),
    };
    ui.set_vram_text(vram.into());
    ui.set_ram_text(ram.into());

    ui.set_gpu_text(
        match &snap.hardware {
            Some(hw) if !hw.gpus.is_empty() => hw
                .gpus
                .iter()
                .map(|g| {
                    // 功耗 / 功耗限制（如 57W / 100W），再温度、占用率
                    let mut t = format!("{}W", g.power.round() as i64);
                    if let Some(lim) = g.power_limit.filter(|v| *v > 0.0) {
                        t.push_str(&format!(" / {}W", lim.round() as i64));
                    }
                    t.push_str(&format!(" · {}°C · {}%", g.temp, g.util));
                    t
                })
                .collect::<Vec<_>>()
                .join(" · "),
            _ => "-".to_string(),
        }
        .into(),
    );

    // 功耗：GPU 实测（SSE hardware.gpus 功耗合计）+ CPU/内存/硬盘/风扇/屏幕估算
    // → CPU 功耗与整机功耗（推算逻辑见 src/power.rs，全程不走 WMI）
    let gpu_w = snap.hardware.as_ref().and_then(|hw| {
        let s: f64 = hw.gpus.iter().filter(|g| g.power > 0.0).map(|g| g.power).sum();
        if s > 0.0 { Some(s) } else { None }
    });
    let ram_total = snap.hardware.as_ref().map(|hw| hw.ram_total).unwrap_or(0);
    let pwr = power::estimate(gpu_w, ram_total);
    ui.set_cpu_text(format!("{}W", pwr.cpu_w.round()).into());
    ui.set_total_text(
        match pwr.total_w {
            Some(v) => format!("{}W", v.round()),
            None => "-".to_string(),
        }
        .into(),
    );
    // GPU 温度柱状条：柱高 + 颜色随温度变化（蓝→青→琥珀→橙→红，类天气预报）
    if let Some(hw) = &snap.hardware {
        if let Some(g) = hw.gpus.first() {
            chart::push_temp(g.temp as f32);
            let scale = ui.window().scale_factor();
            let w = (228.0 * scale).round() as u32;
            let h = (14.0 * scale).round() as u32;
            let rgba = chart::build_temp_bars(w, h);
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, w, h);
            ui.set_temp_chart(slint::Image::from_rgba8(buf));
        }
    }

    ui.set_totals_text(
        match &snap.totals {
            Some(t) => format!(
                "{} req · in {} · out {} · ${:.2}",
                t.requests,
                state::k(t.prompt),
                state::k(t.written),
                t.cost_usd
            ),
            None => String::new(),
        }
        .into(),
    );

    // collapsed_decode/prefill 由动画定时器写缓动值（折叠 bar 也平滑），这里不再写

    ui.set_dot_color(if busy {
        accent()
    } else {
        color(85, 85, 95)
    });

    // 托盘悬浮简报：状态 / 速度 / GPU
    let mut lines = vec![format!("Basalt · {status}")];
    lines.push(format!(
        "decode {} · prefill {}",
        decode.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into()),
        prefill.map(|v| format!("{v:.0}")).unwrap_or_else(|| "-".into())
    ));
    if let Some(hw) = &snap.hardware {
        if let Some(g) = hw.gpus.first() {
            lines.push(format!("GPU {}°C · {}%", g.temp, g.util));
        }
    }
    update_tray_tip(&lines.join("\n"));
}

/// 同步启动状态到 UI（按钮文案/禁用 + 提示文本/颜色）
/// 按当前语言把全部 i18n 文案写入 UI（启动 / 切换语言 / 打开设置时调用）。
fn apply_i18n(ui: &MainWindow) {
    let s = i18n::t();
    ui.set_i18n_vram(s.vram.into());
    ui.set_i18n_ram(s.ram.into());
    ui.set_i18n_total(s.total.into());
    ui.set_i18n_status(s.status.into());
    ui.set_i18n_service_url(s.service_url.into());
    ui.set_i18n_api_key(s.api_key.into());
    ui.set_i18n_opacity(s.opacity.into());
    ui.set_i18n_refresh(s.refresh.into());
    ui.set_i18n_autostart(s.autostart.into());
    ui.set_i18n_autostart_on(s.autostart_on.into());
    ui.set_i18n_autostart_off(s.autostart_off.into());
    ui.set_i18n_launch_script(s.launch_script.into());
    ui.set_i18n_choose(s.choose.into());
    ui.set_i18n_cancel(s.cancel.into());
    ui.set_i18n_save(s.save.into());
    ui.set_i18n_language(s.language.into());
    ui.set_cur_lang(i18n::lang().code().into());
}

fn sync_launch_ui(ui: &MainWindow, l: &launcher::Launcher) {
    use launcher::Phase;
    // 引擎已在外部运行（非本面板拉起）：无法启动（端口冲突）也无法卸载，
    // 按钮禁用显示「运行中」
    let s = i18n::t();
    if l.is_external() {
        ui.set_launch_phase(4);
        ui.set_launch_btn_text(s.running.into());
        ui.set_launch_hint(s.not_ours.into());
        ui.set_launch_hint_color(color(132, 132, 143));
        return;
    }
    let phase = l.phase();
    ui.set_launch_phase(match phase {
        Phase::Idle => 0,
        Phase::Starting => 1,
        Phase::Running => 2,
        Phase::Stopping => 3,
    });
    ui.set_launch_btn_text(match phase {
        Phase::Idle => s.start.into(),
        Phase::Starting => s.starting.into(),
        Phase::Running => s.stop.into(),
        Phase::Stopping => s.stopping.into(),
    });
    let hint = l.hint();
    // 仅启动失败提示（Idle 阶段且 hint 非空）标红，其余灰色
    let failed = phase == Phase::Idle && !hint.is_empty();
    ui.set_launch_hint(hint.into());
    ui.set_launch_hint_color(if failed {
        color(255, 107, 107)
    } else {
        color(132, 132, 143)
    });
}

/// 弹出 Windows 文件选择框挑启动脚本，返回选中路径（None = 用户取消）。
/// hwnd 为面板窗口句柄（作对话框父窗口，居中且模态）；为 0 时独立弹出。
fn browse_script_dialog(hwnd: isize) -> Option<String> {
    // 过滤器格式：描述\0模式\0描述\0模式\0\0（双 null 结尾）
    let s = i18n::t();
    let filter = s.dlg_filter;
    let filter_w: Vec<u16> = filter.encode_utf16().collect();
    let title_w = w16(s.dlg_title);
    const MAX_FILE: usize = 512;
    let mut file_buf = vec![0u16; MAX_FILE];
    // OFN_EXPLORER(0x80000) | OFN_FILEMUSTEXIST(0x1000) | OFN_NOCHANGEDIR(0x8)
    const FLAGS: u32 = 0x0008_0000 | 0x0000_1000 | 0x0000_0008;
    let mut ofn = ffi::OPENFILENAMEW {
        l_struct_size: std::mem::size_of::<ffi::OPENFILENAMEW>() as u32,
        hwnd_owner: if hwnd != 0 { hwnd as *mut c_void } else { std::ptr::null_mut() },
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: MAX_FILE as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title_w.as_ptr(),
        flags: FLAGS,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    if unsafe { ffi::GetOpenFileNameW(&mut ofn) } == 0 {
        return None; // 取消或出错
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path = String::from_utf16_lossy(&file_buf[..end]);
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}

// ── 托盘（独立线程 + 隐藏消息窗口） ────────────────────────────────

unsafe extern "system" fn tray_wndproc(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_TRAY {
        let mouse = lp as u32;
        if mouse == WM_RBUTTONUP {
            let id = show_tray_menu(hwnd);
            let m = match id {
                ID_SHOW => Some(TrayMsg::ShowHide),
                ID_TOP => Some(TrayMsg::ToggleTopmost),
                ID_AUTO => Some(TrayMsg::ToggleAutostart),
                ID_EXIT => Some(TrayMsg::Exit),
                _ => None,
            };
            if let (Some(m), Some(tx)) = (m, TRAY_TX.get()) {
                let _ = tx.send(m);
            }
        } else if mouse == WM_LBUTTONDBLCLK {
            if let Some(tx) = TRAY_TX.get() {
                let _ = tx.send(TrayMsg::ShowHide);
            }
        }
        return 0;
    } else if msg == WM_UPDATE_TIP {
        let tip = tray_tip();
        let mut nid = make_nid(hwnd, NIF_TIP);
        set_tip(&mut nid, &tip);
        ffi::Shell_NotifyIconW(NIM_MODIFY, &nid);
        return 0;
    } else if msg == WM_EXIT_WAKE {
        return 0; // 消息循环检测到 EXIT_FLAG 后清理托盘图标退出
    }
    ffi::DefWindowProcW(hwnd, msg, wp, lp)
}

/// 内嵌图标写到临时文件（供 LoadImageW；主线程与托盘线程共用路径）
fn write_icon_file() -> std::path::PathBuf {
    let path = std::env::temp_dir().join("basaltmind_rs.ico");
    if let Err(e) = std::fs::write(&path, ICON_BYTES) {
        eprintln!("写图标失败: {e}");
    }
    path
}

unsafe fn make_nid(hwnd: *mut c_void, flags: u32) -> ffi::NOTIFYICONDATAW {
    ffi::NOTIFYICONDATAW {
        cb_size: std::mem::size_of::<ffi::NOTIFYICONDATAW>() as u32,
        hwnd,
        uid: 1,
        flags,
        callback_msg: WM_TRAY,
        hicon: std::ptr::null_mut(),
        sz_tip: [0; 128],
        dw_state: 0,
        dw_state_mask: 0,
        sz_info: [0; 256],
        timeout_or_version: 0,
        sz_info_title: [0; 64],
        dw_info_flags: 0,
        guid_item: [0; 4],
        h_balloon_icon: std::ptr::null_mut(),
    }
}

fn set_tip(nid: &mut ffi::NOTIFYICONDATAW, text: &str) {
    nid.sz_tip = [0; 128];
    for (i, c) in text.encode_utf16().take(127).enumerate() {
        nid.sz_tip[i] = c;
    }
}

fn tray_tip() -> String {
    TRAY_TIP
        .get()
        .and_then(|m| m.lock().ok())
        .map(|s| s.clone())
        .unwrap_or_default()
}

/// 更新托盘悬浮提示（内容不变则跳过，避免重复刷新）
fn update_tray_tip(text: &str) {
    {
        let m = TRAY_TIP.get_or_init(|| std::sync::Mutex::new(String::new()));
        if let Ok(mut s) = m.lock() {
            if *s == text {
                return;
            }
            *s = text.to_string();
        }
    }
    let h = TRAY_HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            ffi::PostMessageW(h as *mut c_void, WM_UPDATE_TIP, 0, 0);
        }
    }
}

unsafe fn show_tray_menu(hwnd: *mut c_void) -> usize {
    let menu = ffi::CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    let top = if TOPMOST_FLAG.load(Ordering::Relaxed) {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let auto = if AUTOSTART_FLAG.load(Ordering::Relaxed) {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let s = i18n::t();
    let t1 = w16(if window_visible() { s.tray_hide } else { s.tray_show });
    let t2 = w16(s.tray_topmost);
    let t3 = w16(s.tray_autostart);
    let t4 = w16(s.tray_quit);
    ffi::AppendMenuW(menu, MF_STRING, ID_SHOW, t1.as_ptr());
    ffi::AppendMenuW(menu, top, ID_TOP, t2.as_ptr());
    ffi::AppendMenuW(menu, auto, ID_AUTO, t3.as_ptr());
    ffi::AppendMenuW(menu, MF_STRING, ID_EXIT, t4.as_ptr());
    let mut pt = ffi::POINT { x: 0, y: 0 };
    ffi::GetCursorPos(&mut pt);
    ffi::SetForegroundWindow(hwnd);
    let id = ffi::TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    ffi::DestroyMenu(menu);
    id as usize
}

fn spawn_tray(tx: Sender<TrayMsg>, icon_path: std::path::PathBuf) {
    let _ = TRAY_TX.set(tx);
    std::thread::spawn(move || unsafe {
        let inst = ffi::GetModuleHandleW(std::ptr::null());
        let class = w16("BasaltMindRsTray");
        let wc = ffi::WNDCLASSEXW {
            cb_size: std::mem::size_of::<ffi::WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: tray_wndproc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: inst,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            h_br_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        ffi::RegisterClassExW(&wc);
        let hwnd = ffi::CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE as *mut c_void,
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!("创建托盘窗口失败");
            return;
        }

        TRAY_HWND.store(hwnd as isize, Ordering::Relaxed);

        // 图标：主线程已把内嵌 ico 写到临时文件，这里加载
        let icon_w = w16(&icon_path.to_string_lossy());
        let hicon = ffi::LoadImageW(
            std::ptr::null_mut(),
            icon_w.as_ptr(),
            IMAGE_ICON,
            0,
            0,
            LR_LOADFROMFILE | LR_DEFAULTSIZE,
        );

        let mut nid = make_nid(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP);
        if !hicon.is_null() {
            nid.hicon = hicon;
        }
        set_tip(&mut nid, i18n::t().tray_tip);

        let added = ffi::Shell_NotifyIconW(NIM_ADD, &nid);
        dlog(&format!("tray add ret={added} hicon={}" , if hicon.is_null() { "null" } else { "ok" }));

        let mut msg = ffi::MSG {
            hwnd: std::ptr::null_mut(),
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: ffi::POINT { x: 0, y: 0 },
            l_private: 0,
        };
        while ffi::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if EXIT_FLAG.load(Ordering::Relaxed) {
                break;
            }
            ffi::TranslateMessage(&msg);
            ffi::DispatchMessageW(&msg);
        }
        ffi::Shell_NotifyIconW(NIM_DELETE, &nid);
        ffi::DestroyWindow(hwnd);
    });
}

// ── 主程序 ────────────────────────────────────────────────────────

/// 诊断模式：`basalt_mind_rs.exe --probe` 写结果到 %TEMP%\basalt_probe.txt 后退出
fn probe() {
    let out = std::env::temp_dir().join("basalt_probe.txt");
    let (tx, rx) = mpsc::channel::<StreamMsg>();
    let cfg = settings::load();
    let mut stops = Vec::new();
    start_streams(&cfg, &tx, &mut stops);

    let ui = MainWindow::new().expect("ui");
    let _ = ui.window().show();
    let n_state = Arc::new(AtomicUsize::new(0));
    let n_logs = Arc::new(AtomicUsize::new(0));
    let first: Arc<std::sync::Mutex<String>> = Arc::new(std::sync::Mutex::new(String::new()));
    let t0 = Instant::now();

    let tu = ui.as_weak();
    let (c1, c2, c3) = (n_state.clone(), n_logs.clone(), first.clone());
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let Some(ui) = tu.upgrade() else { return };
        if MAIN_HWND.load(Ordering::Relaxed) == 0 {
            MAIN_HWND.store(get_hwnd(&ui.window()), Ordering::Relaxed);
        }
        while let Ok(m) = rx.try_recv() {
            match m {
                StreamMsg::State(s) => {
                    c1.fetch_add(1, Ordering::Relaxed);
                    let mut f = c3.lock().unwrap();
                    if f.is_empty() {
                        *f = s.chars().take(300).collect();
                    }
                }
                StreamMsg::Logs(_) => {
                    c2.fetch_add(1, Ordering::Relaxed);
                }
                StreamMsg::Conn(_) => {}
            }
        }
        if t0.elapsed() >= Duration::from_secs(5) {
            let _ = slint::quit_event_loop();
        }
    });
    let _ = slint::run_event_loop();
    let _ = std::fs::write(
        &out,
        format!(
            "hwnd={} state={} logs={}\nfirst={}\n",
            MAIN_HWND.load(Ordering::Relaxed),
            n_state.load(Ordering::Relaxed),
            n_logs.load(Ordering::Relaxed),
            first.lock().unwrap()
        ),
    );
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--probe") {
        probe();
        return;
    }
    // --min：启动时不弹窗（开机自启走注册表），只驻托盘
    let start_hidden = args.iter().any(|a| a == "--min");
    // 单实例
    unsafe {
        let name = w16("Local\\BasaltMindRs.SingleInstance");
        let _mutex = ffi::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if ffi::GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }

    let cfg = settings::load();
    i18n::set_lang(i18n::Lang::from_code(&cfg.lang));
    settings::autostart_apply(cfg.autostart);
    TOPMOST_FLAG.store(cfg.topmost, Ordering::Relaxed);
    AUTOSTART_FLAG.store(cfg.autostart, Ordering::Relaxed);

    let ui = MainWindow::new().expect("创建 UI 失败");

    // ── 托盘常驻保活（修复：双击托盘隐藏窗口 / 点关闭收进托盘后进程退出） ──
    // Slint 的 Window::hide() 在隐藏窗口的同时会释放该窗口持有的 KeepAlive
    // （strong_component_ref.take()）。当平台 keepalive 计数归零时，Slint 内部
    // 会调用 quit_event_loop() 结束事件循环，main() 随之返回 → 进程退出。
    // 托盘应用需要在窗口隐藏后继续存活，故这里额外获取一个进程级 KeepAlive 并
    // 故意不释放（mem::forget），使计数恒 ≥ 1：hide() 释放窗口那一份后仍余 1，
    // 不会触发退出。主动退出仍走 TrayMsg::Exit 的 quit_event_loop()，不受影响。
    match slint::private_unstable_api::ensure_context() {
        Ok(ctx) => {
            std::mem::forget(ctx.keep_alive());
            dlog("keepalive acquired (tray-resident)");
        }
        Err(e) => dlog(&format!("keepalive acquire failed: {e:?}")),
    }

    let settings_rc = Rc::new(RefCell::new(cfg));
    let show_settings = Rc::new(RefCell::new(false));
    let launch_rc = Rc::new(RefCell::new(launcher::Launcher::new()));
    let pending_state: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let last_render: Rc<RefCell<Instant>> = Rc::new(RefCell::new(Instant::now()));
    let last_request: Rc<RefCell<Option<state::RequestInfo>>> = Rc::new(RefCell::new(None));
    let last_state: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let mut last_log_id: i64 = 0;

    let (stream_tx, stream_rx) = mpsc::channel::<StreamMsg>();
    let (tray_tx, tray_rx) = mpsc::channel::<TrayMsg>();
    let stream_stops: Rc<RefCell<Vec<Arc<AtomicBool>>>> = Rc::new(RefCell::new(Vec::new()));
    start_streams(&settings_rc.borrow(), &stream_tx, &mut stream_stops.borrow_mut());

    let hwnd0: isize = 0; // 占位：真正句柄在 show() 之后取
    MAIN_HWND.store(hwnd0, Ordering::Relaxed);

    // 恢复上次位置：先校验是否仍在屏幕内；-32000 之类的隐藏态坐标直接丢弃并清洗设置
    let pending_pos: Rc<RefCell<Option<(i32, i32)>>> = Rc::new(RefCell::new(None));
    {
        let mut s = settings_rc.borrow_mut();
        match (s.left, s.top) {
            (Some(l), Some(t)) if saved_pos_valid(l, t) => {
                *pending_pos.borrow_mut() = Some((l, t));
            }
            (Some(l), Some(t)) => {
                dlog(&format!("discard invalid saved pos ({l},{t})"));
                s.left = None;
                s.top = None;
                settings::save(&s);
            }
            _ => {}
        }
    }

    // 初始状态
    ui.set_collapsed(settings_rc.borrow().collapsed);
    ui.set_alpha(settings_rc.borrow().opacity as f32);
    ui.set_top_on(settings_rc.borrow().topmost);
    apply_size(&ui, false);
    apply_i18n(&ui);

    // ── 回调接线 ──
    ui.on_toggle_topmost({
        let ui = ui.as_weak();
        let settings_rc = settings_rc.clone();
        move || {
            let mut s = settings_rc.borrow_mut();
            s.topmost = !s.topmost;
            settings::save(&s);
            TOPMOST_FLAG.store(s.topmost, Ordering::Relaxed);
            set_topmost(MAIN_HWND.load(Ordering::Relaxed), s.topmost);
            dlog(&format!("cb topmost={}", s.topmost));
            if let Some(ui) = ui.upgrade() {
                ui.set_top_on(s.topmost);
            }
        }
    });

    ui.on_toggle_collapse({
        let ui = ui.as_weak();
        let settings_rc = settings_rc.clone();
        let show_settings = show_settings.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            // 以 UI 当前状态为准取反：双击状态机（展开→折叠→球→bar）只改 ui.collapsed，
            // 若这里翻 settings 里的旧值会与 UI 脱节，导致第一次点击“空翻”无可见变化
            let settings_open = *show_settings.borrow();
            let collapsed = if settings_open {
                // 设置面板打开时点折叠 = 退出设置并直接折成 bar
                //（与双击「展开→折叠」效果一致，无需先点「取消」）
                *show_settings.borrow_mut() = false;
                ui.set_show_settings(false);
                ui.set_cfg_opacity(settings_rc.borrow().opacity as f32);
                true
            } else {
                !ui.get_collapsed()
            };
            {
                let mut s = settings_rc.borrow_mut();
                s.collapsed = collapsed;
                settings::save(&s);
            }
            ui.set_collapsed(collapsed);
            dlog(&format!(
                "cb collapsed={collapsed} settings_open={settings_open}"
            ));
            apply_size(&ui, *show_settings.borrow());
        }
    });

    ui.on_close_to_tray({
        let ui = ui.as_weak();
        let settings_rc = settings_rc.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            {
                let mut s = settings_rc.borrow_mut();
                persist_window_pos(&mut s);
                settings::save(&s);
            }
            // 用 Slint 自己的 hide()：只是把窗口设为不可见，不销毁窗口，
            // 事件循环/定时器/Tray 线程继续跑（组件句柄 ui 仍在 main 里存活）
            ui.window().hide().ok();
            dlog("close-to-tray hidden");
        }
    });

    ui.on_start_drag(move || {
        let h = MAIN_HWND.load(Ordering::Relaxed);
        dlog(&format!("cb start-drag hwnd={h}"));
        if h == 0 {
            return;
        }
        unsafe {
            let mut pt = ffi::POINT { x: 0, y: 0 };
            ffi::GetCursorPos(&mut pt);
            let mut r = ffi::RECT { l: 0, t: 0, r: 0, b: 0 };
            ffi::GetWindowRect(h as *mut c_void, &mut r);
            GRAB_DX.store((pt.x - r.l) as i64, Ordering::Relaxed);
            GRAB_DY.store((pt.y - r.t) as i64, Ordering::Relaxed);
            DRAG_START_X.store(r.l as i64, Ordering::Relaxed);
            DRAG_START_Y.store(r.t as i64, Ordering::Relaxed);
            DRAG_ACTIVE.store(true, Ordering::Relaxed);
            dlog("drag begin");
        }
    });

    ui.on_toggle_settings({
        let ui = ui.as_weak();
        let show_settings = show_settings.clone();
        let settings_rc = settings_rc.clone();
        let launch_rc = launch_rc.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let v = !*show_settings.borrow();
            *show_settings.borrow_mut() = v;
            dlog(&format!("cb settings={v}"));
            if v {
                let s = settings_rc.borrow();
                ui.set_cfg_url(s.base_url.clone().into());
                ui.set_cfg_key(s.api_key.clone().into());
                ui.set_cfg_opacity(s.opacity as f32);
                ui.set_cfg_refresh(s.refresh_ms as f32 / 1000.0);
                ui.set_cfg_autostart(s.autostart);
                ui.set_cfg_script(s.launch_script.clone().into());
                apply_i18n(&ui);
                sync_launch_ui(&ui, &launch_rc.borrow());
            } else {
                ui.set_cfg_opacity(settings_rc.borrow().opacity as f32);
            }
            ui.set_show_settings(v);
            apply_size(&ui, v);
        }
    });

    ui.on_cancel_settings({
        let ui = ui.as_weak();
        let show_settings = show_settings.clone();
        let settings_rc = settings_rc.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            *show_settings.borrow_mut() = false;
            ui.set_show_settings(false);
            ui.set_cfg_opacity(settings_rc.borrow().opacity as f32);
            apply_size(&ui, false);
        }
    });

    ui.on_save_settings({
        let ui = ui.as_weak();
        let show_settings = show_settings.clone();
        let settings_rc = settings_rc.clone();
        let stream_stops = stream_stops.clone();
        let stream_tx = stream_tx.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let url = ui.get_cfg_url().to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return; // 地址无效：保持面板打开
            }
            {
                let mut s = settings_rc.borrow_mut();
                s.base_url = url.trim_end_matches('/').to_string();
                s.api_key = ui.get_cfg_key().to_string();
                s.opacity = ui.get_cfg_opacity() as f64;
                s.refresh_ms = (ui.get_cfg_refresh() * 1000.0) as i32;
                s.autostart = ui.get_cfg_autostart();
                s.launch_script = ui.get_cfg_script().to_string();
                settings::save(&s);
            }
            let snap = settings_rc.borrow().clone();
            AUTOSTART_FLAG.store(snap.autostart, Ordering::Relaxed);
            settings::autostart_apply(snap.autostart);
            ui.set_alpha(snap.opacity as f32);
            start_streams(&snap, &stream_tx, &mut stream_stops.borrow_mut());
            *show_settings.borrow_mut() = false;
            ui.set_show_settings(false);
            apply_size(&ui, false);
        }
    });

    ui.on_launch_click({
        let ui = ui.as_weak();
        let launch_rc = launch_rc.clone();
        let settings_rc = settings_rc.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let mut l = launch_rc.borrow_mut();
            match l.phase() {
                // 未启动 → 用设置面板当前填写的脚本路径拉起。启动被接受后即把路径
                // 写入设置并落盘（重启后面板仍在，无需先点「保存」）。引擎已在外部
                // 运行时不重复拉起（端口冲突），按钮此时也已禁用。
                launcher::Phase::Idle if !l.is_external() => {
                    let script = ui.get_cfg_script().to_string();
                    l.start(&script);
                    // 修复：启动被接受（进入 Starting）即持久化脚本路径，
                    // 否则「不点保存就重启」会丢失已填路径
                    if l.phase() == launcher::Phase::Starting {
                        let mut s = settings_rc.borrow_mut();
                        s.launch_script = script.clone();
                        settings::save(&s);
                    }
                }
                // 运行中 → 安全卸载（结束进程树）
                launcher::Phase::Running => l.unload(),
                // 启动中 / 卸载中 / 外部引擎运行中：按钮已禁用，这里兜底忽略
                _ => {}
            }
            sync_launch_ui(&ui, &l);
        }
    });

    ui.on_browse_script({
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            // 以面板窗口为父弹文件选择框；选中后回填输入框（是否保存仍由「保存」决定）
            let hwnd = MAIN_HWND.load(Ordering::Relaxed);
            if let Some(path) = browse_script_dialog(hwnd) {
                dlog(&format!("browse script selected: {path}"));
                ui.set_cfg_script(path.into());
            }
        }
    });

    // 模型名链接：用系统默认浏览器打开配置中的服务地址（以已保存的 base_url 为准）
    ui.on_model_link_click({
        let settings_rc = settings_rc.clone();
        move || {
            let url = settings_rc.borrow().base_url.clone();
            dlog(&format!("model link click -> {url}"));
            if url.is_empty() {
                return;
            }
            let op = w16("open");
            let url_w = w16(&url);
            let ret = unsafe {
                ffi::ShellExecuteW(
                    MAIN_HWND.load(Ordering::Relaxed) as *mut c_void,
                    op.as_ptr(),
                    url_w.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            dlog(&format!("shell execute ret={ret}")); // >32 = 成功
        }
    });

    // 语言选项卡：切换语言 + 立即持久化 + 刷新全部文案（静态/动态/托盘）
    ui.on_lang_changed({
        let ui = ui.as_weak();
        let settings_rc = settings_rc.clone();
        let last_state = last_state.clone();
        let last_request = last_request.clone();
        let launch_rc = launch_rc.clone();
        move |lang| {
            let Some(ui) = ui.upgrade() else { return };
            let l = i18n::Lang::from_code(&lang.to_string());
            i18n::set_lang(l);
            {
                let mut s = settings_rc.borrow_mut();
                s.lang = l.code().to_string();
                settings::save(&s);
            }
            apply_i18n(&ui);
            // 重渲染动态文案（状态 / 速度提示 / 连接 / 托盘简报）
            if let Some(data) = last_state.borrow().clone() {
                render_state(&data, &ui, &mut *last_request.borrow_mut());
            }
            sync_launch_ui(&ui, &launch_rc.borrow());
            // 强制重绘连接链路图文字（其缓存键不含语言）
            LAST_CONN_KEY.store(u64::MAX, Ordering::Relaxed);
        }
    });

    // ── UI 定时器：托盘消息 + 流数据 + 节流渲染 ──
    let timer_ui = ui.as_weak();
    let timer_settings = settings_rc.clone();
    let show_settings_tick = show_settings.clone();
    let launch_tick = launch_rc.clone();
    let pending_pos_tick = pending_pos.clone();
    let timer = Timer::default();
    timer.start(
        TimerMode::Repeated,
        Duration::from_millis(200),
        move || {
            let Some(ui) = timer_ui.upgrade() else { return };

            // 事件循环跑起来后原生窗口才就绪：首 tick 取句柄、去边框、置顶（失败下 tick 重试）
            if MAIN_HWND.load(Ordering::Relaxed) == 0 {
                let h = get_hwnd(&ui.window());
                if h != 0 {
                    MAIN_HWND.store(h, Ordering::Relaxed);
                    // 用 Win32 物理像素恢复位置，避免 Slint 逻辑/物理坐标换算在高 DPI 下偏移
                    if let Some((x, y)) = pending_pos_tick.borrow_mut().take() {
                        unsafe {
                            ffi::SetWindowPos(
                                h as *mut c_void,
                                std::ptr::null_mut(),
                                x,
                                y,
                                0,
                                0,
                                SWP_NOSIZE | 0x0004 | SWP_NOACTIVATE, // NOSIZE | NOZORDER | NOACTIVATE
                            );
                        }
                    }
                    ensure_on_screen(h);
                    set_topmost(h, timer_settings.borrow().topmost);
                    // 窗口图标（任务栏/Alt-Tab）
                    unsafe {
                        let p = w16(
                            &std::env::temp_dir()
                                .join("basaltmind_rs.ico")
                                .to_string_lossy(),
                        );
                        let big = ffi::LoadImageW(
                            std::ptr::null_mut(),
                            p.as_ptr(),
                            IMAGE_ICON,
                            48,
                            48,
                            LR_LOADFROMFILE,
                        );
                        let small = ffi::LoadImageW(
                            std::ptr::null_mut(),
                            p.as_ptr(),
                            IMAGE_ICON,
                            16,
                            16,
                            LR_LOADFROMFILE,
                        );
                        if !big.is_null() {
                            ffi::SendMessageW(h as *mut c_void, WM_SETICON, ICON_BIG, big as isize);
                        }
                        if !small.is_null() {
                            ffi::SendMessageW(
                                h as *mut c_void,
                                WM_SETICON,
                                ICON_SMALL,
                                small as isize,
                            );
                        }
                    }
                    dlog(&format!(
                        "first-tick hwnd={h} size={:?} pos={:?} scale={}",
                        ui.window().size(),
                        ui.window().position(),
                        ui.window().scale_factor()
                    ));
                    apply_size(&ui, *show_settings_tick.borrow());
                }
            }

            // 趋势图呼吸/滚动动画已移至 30fps 动画定时器（见下方 anim_timer）

            while let Ok(m) = tray_rx.try_recv() {
                match m {
                    TrayMsg::ShowHide => {
                        if window_visible() {
                            // 用 Slint 自己的 hide()（内部走 winit set_visible），
                            // 事件循环和定时器继续运行，窗口只是不可见
                            let _ = ui.window().hide();
                            dlog("tray hide");
                        } else {
                            // 必须用 Slint 的 show() 而不是裸 winit set_visible(true)：
                            // 后者不会把 Slint 内部的可见状态从 Hidden 改成 Shown，
                            // 因此不会绘制首帧（窗口一片黑），也不会重设窗口尺寸。
                            let _ = ui.window().show();
                            // winit 显示时会按首选尺寸重设窗口，这里立即恢复真实尺寸+置顶+取句柄
                            if MAIN_HWND.load(Ordering::Relaxed) == 0 {
                                MAIN_HWND.store(get_hwnd(&ui.window()), Ordering::Relaxed);
                            }
                            apply_size(&ui, *show_settings_tick.borrow());
                            ensure_on_screen(MAIN_HWND.load(Ordering::Relaxed));
                            set_topmost(MAIN_HWND.load(Ordering::Relaxed), timer_settings.borrow().topmost);
                            dlog("tray show");
                        }
                    }
                    TrayMsg::ToggleTopmost => {
                        let mut s = timer_settings.borrow_mut();
                        s.topmost = !s.topmost;
                        settings::save(&s);
                        TOPMOST_FLAG.store(s.topmost, Ordering::Relaxed);
                        set_topmost(MAIN_HWND.load(Ordering::Relaxed), s.topmost);
                        ui.set_top_on(s.topmost);
                    }
                    TrayMsg::ToggleAutostart => {
                        let mut s = timer_settings.borrow_mut();
                        s.autostart = !s.autostart;
                        settings::save(&s);
                        AUTOSTART_FLAG.store(s.autostart, Ordering::Relaxed);
                        settings::autostart_apply(s.autostart);
                    }
                    TrayMsg::Exit => {
                        {
                            let mut s = timer_settings.borrow_mut();
                            persist_window_pos(&mut s);
                            settings::save(&s);
                        }
                        EXIT_FLAG.store(true, Ordering::Relaxed);
                        // 唤醒托盘线程的 GetMessage，让它干净地删掉托盘图标再退出
                        let th = TRAY_HWND.load(Ordering::Relaxed);
                        if th != 0 {
                            unsafe {
                                ffi::PostMessageW(th as *mut c_void, WM_EXIT_WAKE, 0, 0);
                            }
                        }
                        let _ = slint::quit_event_loop();
                    }
                }
            }

            while let Ok(m) = stream_rx.try_recv() {
                match m {
                    StreamMsg::State(s) => *pending_state.borrow_mut() = Some(s),
                    StreamMsg::Logs(s) => handle_logs(&s, &ui, &mut last_log_id),
                    StreamMsg::Conn(on) => {
                        // 连接状态：链路图动画由 update_conn_icon 驱动（0=未连接 2=已连接）
                        let new_state = if on { 2 } else { 0 };
                        if CONN_STATE.swap(new_state, Ordering::Relaxed) != new_state {
                            CONN_SINCE.store(now_ms(), Ordering::Relaxed);
                        }
                        update_tray_tip(if on {
                            i18n::t().tray_connected
                        } else {
                            i18n::t().tray_disconnected
                        });
                    }
                }
            }

            let pending = pending_state.borrow_mut().take();
            if let Some(data) = pending {
                let interval =
                    Duration::from_millis(timer_settings.borrow().refresh_ms.max(100) as u64);
                if last_render.borrow().elapsed() >= interval {
                    *last_render.borrow_mut() = Instant::now();
                    *last_state.borrow_mut() = Some(data.clone());
                    render_state(&data, &ui, &mut *last_request.borrow_mut());
                } else {
                    *pending_state.borrow_mut() = Some(data);
                }
            }

            // 启动状态机：子进程自行退出收尾 / 启动中→引擎已连接则转运行中
            let connected = CONN_STATE.load(Ordering::Relaxed) == 2;
            if launch_tick.borrow_mut().poll(connected) {
                sync_launch_ui(&ui, &launch_tick.borrow());
            }
        },
    );

    let icon_path = write_icon_file();
    spawn_tray(tray_tx, icon_path);

    // ── 30fps 动画定时器：仅负责趋势图丝滑滚动 ──
    // 数字（decode/prefill/上下文圆环）由 render_state 按 1Hz 直接写入真实值
    // （实时、无缓动）；本定时器只做趋势图 30fps 时间轴匀速滚动 + 空闲降帧省 CPU。
    let anim_ui = ui.as_weak();
    // 引擎最近一次忙的时刻（ms），用于空闲降帧判定；初始为当前时间，启动后有完整宽限期
    let last_busy_ms = Rc::new(RefCell::new(now_ms()));
    let anim_timer = Timer::default();
    anim_timer.start(TimerMode::Repeated, Duration::from_millis(33), move || {
        let Some(ui) = anim_ui.upgrade() else { return };
        // 追踪引擎忙闲（供空闲降帧判定），每帧都更新、与可见性无关
        let busy = BUSY_FLAG.load(Ordering::Relaxed);
        if busy {
            *last_busy_ms.borrow_mut() = now_ms();
        }

        // 仅窗口可见且非小球模式才做 UI 工作
        if !window_visible() || ui.get_in_ball() {
            return;
        }

        // 折叠态 / 设置面板：趋势图不可见，无需滚动（数字已由 render_state 1Hz 直写）
        if ui.get_collapsed() || ui.get_show_settings() {
            return;
        }

        // 展开态·空闲降帧：连续空闲超过宽限期才跳过本帧图表重绘（趋势图已静止）。
        // 忙时立即恢复 30fps（busy 每帧更新、无宽限期），满足「任务一来马上切 30」。
        if !busy && now_ms().saturating_sub(*last_busy_ms.borrow()) >= IDLE_GRACE_MS {
            return;
        }
        // 趋势图：时间轴定位（匀速滚动），phase 驱动末端呼吸
        update_chart(&ui, busy, now_ms());
    });

    // 连接链路图动画：50ms 驱动流动点/一次性淡入（仅展开态可见时）
    let icon_ui = ui.as_weak();
    let icon_timer = Timer::default();
    icon_timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let Some(ui) = icon_ui.upgrade() else { return };
        if ui.get_collapsed() || ui.get_show_settings() {
            return;
        }
        update_conn_icon(&ui);
    });

    // 拖动定时器：16ms 轮询光标，拖动期间实时移窗；松手时按就近原则判定贴边收球 / 恢复面板
    let drag_ui = ui.as_weak();
    let drag_show_settings = show_settings.clone();
    let drag_settings = settings_rc.clone();
    let drag_timer = Timer::default();
    drag_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        if !DRAG_ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let h = MAIN_HWND.load(Ordering::Relaxed);
        if h == 0 {
            DRAG_ACTIVE.store(false, Ordering::Relaxed);
            return;
        }
        unsafe {
            // 左键已松开 → 结束拖动；位移太小视为单击，间隔内再次单击 = 双击
            if (ffi::GetAsyncKeyState(0x01) as u16 & 0x8000) == 0 {
                DRAG_ACTIVE.store(false, Ordering::Relaxed);
                let mut r = ffi::RECT { l: 0, t: 0, r: 0, b: 0 };
                ffi::GetWindowRect(h as *mut c_void, &mut r);
                let moved = (r.l as i64 - DRAG_START_X.load(Ordering::Relaxed)).abs()
                    + (r.t as i64 - DRAG_START_Y.load(Ordering::Relaxed)).abs()
                    >= 6;
                if moved {
                    LAST_CLICK_MS.store(0, Ordering::Relaxed); // 真拖动，取消双击计数
                } else if let Some(ui) = drag_ui.upgrade() {
                    // 未位移 = 单击；与上次单击间隔内再单击即双击（Win32 轮询比 winit double-clicked 可靠）
                    let now = now_ms();
                    let prev = LAST_CLICK_MS.swap(0, Ordering::Relaxed);
                    if prev != 0 && now.saturating_sub(prev) <= DBL_CLICK_MS {
                        let mut pt = ffi::POINT { x: 0, y: 0 };
                        ffi::GetCursorPos(&mut pt);
                        dlog(&format!("dbl-click at ({},{})", pt.x, pt.y));
                        if BALL_MODE.load(Ordering::Relaxed) {
                            // 球 → 折叠 bar：就地展开；水平方向靠边时向内挪动让 bar 完整显示，上下不处理
                            BALL_MODE.store(false, Ordering::Relaxed);
                            ui.set_in_ball(false);
                            ui.set_collapsed(true);
                            // 同步持久化状态，避免与 settings.collapsed 脱节
                            drag_settings.borrow_mut().collapsed = true;
                            settings::save(&drag_settings.borrow());
                            let scale = ui.window().scale_factor();
                            let pw = (W_WINDOW * scale) as i32;
                            let ph = (H_COLLAPSED * scale) as i32;
                            ui.set_card_h(H_COLLAPSED - 24.0);
                            let mut br = ffi::RECT { l: 0, t: 0, r: 0, b: 0 };
                            ffi::GetWindowRect(h as *mut c_void, &mut br);
                            let work =
                                get_work_area(h).unwrap_or(ffi::RECT { l: 0, t: 0, r: 0, b: 0 });
                            let x = clamp_i32(br.l, work.l, work.r - pw);
                            let y = br.t; // 上下不需要处理
                            ffi::SetWindowPos(
                                h as *mut c_void,
                                std::ptr::null_mut(),
                                x,
                                y,
                                pw,
                                ph,
                                0x0004 | 0x0010,
                            );
                            dlog(&format!(
                                "ball->bar in-place pos=({x},{y}) ball=({},{})",
                                br.l, br.t
                            ));
                        } else if ui.get_collapsed() {
                            // 折叠 → 球：球心放在双击点
                            let scale = ui.window().scale_factor();
                            let bw = (BALL_D * scale) as i32;
                            let bh = (BALL_D * scale) as i32;
                            let work =
                                get_work_area(h).unwrap_or(ffi::RECT { l: 0, t: 0, r: 0, b: 0 });
                            let x = clamp_i32(pt.x - bw / 2, work.l, work.r - bw);
                            let y = clamp_i32(pt.y - bh / 2, work.t, work.b - bh);
                            ffi::SetWindowPos(
                                h as *mut c_void,
                                std::ptr::null_mut(),
                                x,
                                y,
                                bw,
                                bh,
                                0x0004 | 0x0010,
                            );
                            BALL_MODE.store(true, Ordering::Relaxed);
                            ui.set_in_ball(true);
                            // 球是折叠 bar 的紧凑形态，逻辑状态保持折叠并持久化
                            drag_settings.borrow_mut().collapsed = true;
                            settings::save(&drag_settings.borrow());
                            dlog(&format!("bar->ball pos=({x},{y})"));
                        } else {
                            // 展开 → 折叠
                            *drag_show_settings.borrow_mut() = false;
                            ui.set_show_settings(false);
                            ui.set_collapsed(true);
                            drag_settings.borrow_mut().collapsed = true;
                            settings::save(&drag_settings.borrow());
                            apply_size(&ui, false);
                            dlog("expand->collapse");
                        }
                    } else {
                        LAST_CLICK_MS.store(now, Ordering::Relaxed);
                    }
                }
                return;
            }
            let mut pt = ffi::POINT { x: 0, y: 0 };
            ffi::GetCursorPos(&mut pt);
            let x = pt.x - GRAB_DX.load(Ordering::Relaxed) as i32;
            let y = pt.y - GRAB_DY.load(Ordering::Relaxed) as i32;
            ffi::SetWindowPos(
                h as *mut c_void,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | 0x0004,
            );
        }
    });

    if start_hidden {
        dlog("start hidden (--min)");
    } else {
        ui.window().show().expect("显示窗口失败");
    }
    slint::run_event_loop().expect("事件循环失败");
}

#[cfg(test)]
mod tests {
    use super::ffi::OPENFILENAMEW;
    use std::mem::{size_of, zeroed};

    /// 验证 OPENFILENAMEW 的 repr(C) 布局符合 x64 C 对齐规则。
    /// 字段顺序或类型写错会改变偏移/大小，导致 GetOpenFileNameW 行为异常。
    #[test]
    fn openfilenamew_layout_x64() {
        // 总大小 152（含扩展成员 pvReserved / dwReserved / FlagsEx）
        assert_eq!(size_of::<OPENFILENAMEW>(), 152);
        let base: OPENFILENAMEW = unsafe { zeroed() };
        let p = &base as *const _ as usize;
        assert_eq!(&base.hwnd_owner as *const _ as usize - p, 8);
        assert_eq!(&base.lpstr_filter as *const _ as usize - p, 24);
        assert_eq!(&base.lpstr_file as *const _ as usize - p, 48);
        assert_eq!(&base.flags as *const _ as usize - p, 96);
        assert_eq!(&base.lpfn_hook as *const _ as usize - p, 120);
    }
}
