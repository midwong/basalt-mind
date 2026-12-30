// ── 引擎启动脚本管理 ────────────────────────────────────────────────
// 支持 .cmd / .bat（cmd.exe /C）与 .ps1（powershell.exe -File）。
// 点击「启动」后进入 Starting（按钮禁用）；SSE 状态流连上（引擎正常启动）
// 转 Running，按钮变「卸载」；点击「卸载」后台安全结束进程树：
// 先优雅发关闭消息，1.2s 内未退出再强杀。脚本进程应前台运行引擎
// （引擎作为脚本的子进程，才能随进程树一起卸载）。
//
// 提示文案以 HintSpec 结构化保存，显示时（hint()）按当前语言格式化，
// 因此运行中切换语言也能正确翻译。

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use std::os::windows::process::CommandExt;

use crate::ffi;

/// 隐藏窗口 / 不弹控制台：后台常驻
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 启动阶段（对应 UI launch-phase：0=未启动 1=启动中 2=运行中 3=卸载中）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Starting,
    Running,
    Stopping,
}

/// 结构化提示：保存键 + 动态参数，显示时按当前语言格式化
#[derive(Debug, Clone)]
pub enum HintSpec {
    None,
    NoScript,
    ScriptMissing(String),
    BadExt,
    Waiting,
    StartFailed(String),
    Unloading,
    ChildExited,
}

pub struct Launcher {
    phase: Phase,
    hint: HintSpec,
    child: Option<Child>,
    /// 引擎已在外部运行（非本面板拉起）：Idle 且无子进程但 SSE 已连接。
    /// 此时既不能重复启动（端口冲突），也无法卸载（进程不属于本面板），按钮禁用显示「运行中」。
    external: bool,
}

impl Launcher {
    pub fn new() -> Self {
        Launcher {
            phase: Phase::Idle,
            hint: HintSpec::None,
            child: None,
            external: false,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 当前语言的提示文案（带参数者在此格式化）
    pub fn hint(&self) -> String {
        let s = crate::i18n::t();
        match &self.hint {
            HintSpec::None => String::new(),
            HintSpec::NoScript => s.hint_no_script.to_string(),
            HintSpec::ScriptMissing(p) => s.hint_script_missing.replace("{}", p),
            HintSpec::BadExt => s.hint_bad_ext.to_string(),
            HintSpec::Waiting => s.hint_waiting.to_string(),
            HintSpec::StartFailed(e) => s.hint_start_failed.replace("{}", e),
            HintSpec::Unloading => s.hint_unloading.to_string(),
            HintSpec::ChildExited => s.hint_child_exited.to_string(),
        }
    }

    /// 引擎是否已在外部运行（非本面板拉起）
    pub fn is_external(&self) -> bool {
        self.external
    }

    /// 点击「启动」：校验脚本并拉起进程；失败原因写入 hint。
    pub fn start(&mut self, script: &str) {
        if self.phase != Phase::Idle {
            return;
        }
        let path = script.trim();
        if path.is_empty() {
            self.hint = HintSpec::NoScript;
            return;
        }
        let p = Path::new(path);
        if !p.exists() {
            self.hint = HintSpec::ScriptMissing(path.to_string());
            return;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let mut cmd = match ext.as_str() {
            "cmd" | "bat" => {
                let mut c = Command::new("cmd.exe");
                c.args(["/C", path]);
                c
            }
            "ps1" => {
                let mut c = Command::new("powershell.exe");
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", path]);
                c
            }
            _ => {
                self.hint = HintSpec::BadExt;
                return;
            }
        };
        // 脚本内的相对路径以脚本所在目录解析
        if let Some(dir) = p.parent() {
            if !dir.as_os_str().is_empty() {
                cmd.current_dir(dir);
            }
        }
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                self.child = Some(child);
                self.phase = Phase::Starting;
                self.hint = HintSpec::Waiting;
                crate::dlog(&format!("launch spawn pid={pid} script={path}"));
            }
            Err(e) => {
                self.hint = HintSpec::StartFailed(e.to_string());
                crate::dlog(&format!("launch spawn failed: {e}"));
            }
        }
    }

    /// 点击「卸载」：后台线程安全结束进程树（先优雅、超时强杀）。
    /// 子进程退出后由 poll() 收尾回到 Idle。
    pub fn unload(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let pid = child.id();
        self.phase = Phase::Stopping;
        self.hint = HintSpec::Unloading;
        crate::dlog(&format!("launch unload pid={pid}"));
        std::thread::spawn(move || {
            // 1) 优雅：向进程树发关闭消息（GUI 进程有效；纯控制台进程无感）
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            // 2) 最多等 1.2s，仍存活则强杀（进程已退出时 taskkill 自然失败，无副作用）
            for _ in 0..12 {
                if !proc_alive(pid) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if proc_alive(pid) {
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        });
    }

    /// 定时器轮询：阶段有变化时返回 true（UI 需刷新）。
    /// - 子进程自行退出 → 回 Idle（Starting 阶段退出视为启动失败）
    /// - Starting 且引擎已连接（SSE 状态流 200）→ Running
    /// - 引擎已在外部运行（Idle 且无子进程但已连接）→ external 标记，按钮禁用「运行中」
    pub fn poll(&mut self, connected: bool) -> bool {
        let mut changed = false;
        let mut phase_changed = false;
        if let Some(child) = self.child.as_mut() {
            if let Ok(Some(_)) = child.try_wait() {
                self.child = None;
                match self.phase {
                    Phase::Starting => {
                        self.phase = Phase::Idle;
                        self.hint = HintSpec::ChildExited;
                    }
                    _ => {
                        self.phase = Phase::Idle;
                        self.hint = HintSpec::None;
                    }
                }
                crate::dlog("launch child exited");
                phase_changed = true;
                changed = true;
            }
        }
        if self.phase == Phase::Starting && connected {
            self.phase = Phase::Running;
            self.hint = HintSpec::None;
            changed = true;
        }
        // 外部引擎判定：阶段刚变化的同一轮跳过，避免卸载自家引擎后
        // （SSE 尚未断开）按钮闪现「运行中」
        if !phase_changed {
            let external_now = self.phase == Phase::Idle && self.child.is_none() && connected;
            if external_now != self.external {
                self.external = external_now;
                changed = true;
            }
        }
        changed
    }
}

/// 进程是否存活（OpenProcess + GetExitCodeProcess，只读查询、跨线程安全）
fn proc_alive(pid: u32) -> bool {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = ffi::OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let alive = ffi::GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE;
        ffi::CloseHandle(h);
        alive
    }
}
