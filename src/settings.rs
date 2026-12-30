use std::path::PathBuf;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct Settings {
    #[serde(default = "def_topmost")] pub topmost: bool,
    #[serde(default)] pub collapsed: bool,
    #[serde(default)] pub autostart: bool,
    #[serde(default)] pub left: Option<i32>,
    #[serde(default)] pub top: Option<i32>,
    #[serde(default = "def_url")] pub base_url: String,
    #[serde(default)] pub api_key: String,
    #[serde(default = "def_opacity")] pub opacity: f64,
    #[serde(default = "def_refresh")] pub refresh_ms: i32,
    /// 引擎启动脚本路径（.cmd / .bat / .ps1），空 = 未配置
    #[serde(default)] pub launch_script: String,
    /// 界面语言："zh" / "en"，默认中文
    #[serde(default = "def_lang")] pub lang: String,
}

fn def_topmost() -> bool { true }
fn def_url() -> String { "http://127.0.0.1:8080".into() }
fn def_opacity() -> f64 { 0.7 }
fn def_refresh() -> i32 { 1000 }
fn def_lang() -> String { "zh".into() }

impl Default for Settings {
    fn default() -> Self {
        Settings {
            topmost: true,
            collapsed: false,
            autostart: false,
            left: None,
            top: None,
            base_url: def_url(),
            api_key: String::new(),
            opacity: 0.7,
            refresh_ms: 1000,
            launch_script: String::new(),
            lang: def_lang(),
        }
    }
}

fn settings_path() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata).join("BasaltMindRs").join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read(settings_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) {
    if let Some(p) = settings_path().parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(settings_path(), json);
    }
}

/// 开机自启：HKCU\...\Run
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "BasaltMindRs";

pub fn autostart_apply(enable: bool) {
    // create_subkey_with_flags：Run 键不存在时自动创建（返回 (RegKey, RegDisposition)）
    let Ok((hkcu, _)) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey_with_flags(RUN_KEY, winreg::enums::KEY_SET_VALUE)
    else {
        return;
    };
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            // --min：开机启动时不弹窗，只驻托盘（托盘图标双击唤出）
            let _ = hkcu.set_value(RUN_NAME, &format!("\"{}\" --min", exe.display()));
        }
    } else {
        let _ = hkcu.delete_value(RUN_NAME);
    }
}
