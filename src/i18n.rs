//! 国际化（中/英）。中文为源语言（默认），英文为译文。
//! GPU / CPU / decode / prefill / t/s 等专用术语两种语言保持一致，不翻译。
//!
//! 用法：`i18n::set_lang(Lang::En)` 切换；`i18n::t()` 取当前语言的全部文案。
//! 带参数的文案以 `{}` 占位，调用处用 `format!` 填充。

use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
    pub fn from_code(s: &str) -> Lang {
        if s.eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::Zh
        }
    }
}

static LANG: AtomicUsize = AtomicUsize::new(0); // 0 = Zh, 1 = En

pub fn set_lang(l: Lang) {
    LANG.store(l as usize, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Zh
    }
}

/// 当前语言下的全部界面文案。
pub struct T {
    // 功耗 / 状态行标签
    pub vram: &'static str,
    pub ram: &'static str,
    pub total: &'static str,
    pub status: &'static str,
    // 状态 / 模型
    pub generating: &'static str,
    pub idle: &'static str,
    pub queued: &'static str,
    pub no_model: &'static str,
    // 速度提示后缀
    pub live: &'static str,
    pub last: &'static str,
    pub last_new_token: &'static str,
    // 连接状态
    pub conn_disconnected: &'static str,
    pub conn_connecting: &'static str,
    pub conn_connected: &'static str,
    // 设置面板
    pub service_url: &'static str,
    pub api_key: &'static str,
    pub opacity: &'static str,
    pub refresh: &'static str,
    pub autostart: &'static str,
    pub autostart_on: &'static str,
    pub autostart_off: &'static str,
    pub launch_script: &'static str,
    pub choose: &'static str,
    pub cancel: &'static str,
    pub save: &'static str,
    pub language: &'static str,
    // 启动按钮
    pub start: &'static str,
    pub stop: &'static str,
    pub starting: &'static str,
    pub stopping: &'static str,
    pub running: &'static str,
    pub not_ours: &'static str,
    // 托盘菜单 / 提示
    pub tray_show: &'static str,
    pub tray_hide: &'static str,
    pub tray_topmost: &'static str,
    pub tray_autostart: &'static str,
    pub tray_quit: &'static str,
    pub tray_tip: &'static str,
    pub tray_connected: &'static str,
    pub tray_disconnected: &'static str,
    // 启动器提示（带 {} 占位的用 format! 填充）
    pub hint_no_script: &'static str,
    pub hint_script_missing: &'static str,
    pub hint_bad_ext: &'static str,
    pub hint_waiting: &'static str,
    pub hint_start_failed: &'static str,
    pub hint_unloading: &'static str,
    pub hint_child_exited: &'static str,
    // 文件选择框
    pub dlg_filter: &'static str,
    pub dlg_title: &'static str,
}

pub fn t() -> T {
    match lang() {
        Lang::Zh => T {
            vram: "显存",
            ram: "内存",
            total: "整机",
            status: "状态",
            generating: "生成中",
            idle: "空闲",
            queued: "排队 {}",
            no_model: "未加载模型",
            live: "实时",
            last: "上次",
            last_new_token: "上次(新token)",
            conn_disconnected: "未连接",
            conn_connecting: "连接中…",
            conn_connected: "已连接",
            service_url: "服务地址",
            api_key: "API 密钥",
            opacity: "透明度",
            refresh: "刷新间隔",
            autostart: "开机自启",
            autostart_on: "已开启",
            autostart_off: "已关闭",
            launch_script: "启动脚本",
            choose: "选择",
            cancel: "取消",
            save: "保存",
            language: "语言",
            start: "启动",
            stop: "卸载",
            starting: "启动中…",
            stopping: "卸载中…",
            running: "运行中",
            not_ours: "非本面板启动，无法卸载",
            tray_show: "显示窗口",
            tray_hide: "隐藏窗口",
            tray_topmost: "窗口置顶",
            tray_autostart: "开机自启",
            tray_quit: "退出",
            tray_tip: "BasaltMind · Basalt 悬浮监控",
            tray_connected: "BasaltMind · 已连接",
            tray_disconnected: "BasaltMind · 未连接",
            hint_no_script: "请先填写启动脚本路径",
            hint_script_missing: "脚本不存在：{}",
            hint_bad_ext: "仅支持 .cmd / .bat / .ps1 脚本",
            hint_waiting: "等待引擎响应…",
            hint_start_failed: "启动失败：{}",
            hint_unloading: "正在卸载引擎…",
            hint_child_exited: "启动失败：脚本进程已退出",
            dlg_filter: "Basalt 启动脚本 (*.cmd;*.bat;*.ps1)\0*.cmd;*.bat;*.ps1\0所有文件\0*.*\0\0",
            dlg_title: "选择启动脚本",
        },
        Lang::En => T {
            vram: "VRAM",
            ram: "RAM",
            total: "Total",
            status: "Status",
            generating: "Generating",
            idle: "Idle",
            queued: "Queued {}",
            no_model: "No model loaded",
            live: "live",
            last: "last",
            last_new_token: "last (new token)",
            conn_disconnected: "Disconnected",
            conn_connecting: "Connecting…",
            conn_connected: "Connected",
            service_url: "Server URL",
            api_key: "API Key",
            opacity: "Opacity",
            refresh: "Refresh",
            autostart: "Autostart",
            autostart_on: "On",
            autostart_off: "Off",
            launch_script: "Startup script",
            choose: "Browse",
            cancel: "Cancel",
            save: "Save",
            language: "Language",
            start: "Start",
            stop: "Stop",
            starting: "Starting…",
            stopping: "Stopping…",
            running: "Running",
            not_ours: "Not started by this panel",
            tray_show: "Show window",
            tray_hide: "Hide window",
            tray_topmost: "Always on top",
            tray_autostart: "Start on boot",
            tray_quit: "Quit",
            tray_tip: "BasaltMind · Basalt floating monitor",
            tray_connected: "BasaltMind · Connected",
            tray_disconnected: "BasaltMind · Disconnected",
            hint_no_script: "Enter a startup script path first",
            hint_script_missing: "Script not found: {}",
            hint_bad_ext: "Only .cmd / .bat / .ps1 supported",
            hint_waiting: "Waiting for engine…",
            hint_start_failed: "Start failed: {}",
            hint_unloading: "Stopping engine…",
            hint_child_exited: "Start failed: script process exited",
            dlg_filter: "Basalt startup script (*.cmd;*.bat;*.ps1)\0*.cmd;*.bat;*.ps1\0All files\0*.*\0\0",
            dlg_title: "Select startup script",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_roundtrip() {
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("zh"), Lang::Zh);
        assert_eq!(Lang::from_code("EN"), Lang::En);
        assert_eq!(Lang::from_code(""), Lang::Zh);
    }

    #[test]
    fn both_languages_have_all_fields() {
        set_lang(Lang::Zh);
        let zh = t();
        set_lang(Lang::En);
        let en = t();
        set_lang(Lang::Zh);
        // 抽查关键文案非空且术语一致
        assert!(!zh.vram.is_empty() && !en.vram.is_empty());
        assert_eq!(zh.total, "整机");
        assert_eq!(en.total, "Total");
    }
}
