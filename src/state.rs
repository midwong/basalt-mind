use serde::Deserialize;

// ── GET /api/state/stream 的 data 结构 ──────────────────────────────

#[derive(Deserialize, Default, Clone)]
pub struct StateSnapshot {
    #[serde(default)] pub slots: Vec<SlotInfo>,
    #[serde(default)] pub engine: EngineInfo,
    #[serde(default)] pub live: LiveInfo,
    #[serde(default)] pub requests: Vec<RequestInfo>,
    #[serde(default)] pub totals: Option<TotalsInfo>,
    #[serde(default)] pub hardware: Option<HardwareInfo>,
    #[serde(default)] pub models: Vec<ModelInfo>,
}

#[derive(Deserialize, Default, Clone)]
pub struct SlotInfo {
    #[serde(default)] pub is_processing: bool,
    #[serde(default)] pub ctx_used: i64,
    #[serde(default, rename = "n_ctx")] pub n_ctx: i64,
}

#[derive(Deserialize, Default, Clone)]
pub struct EngineInfo {
    #[serde(default)] pub model: String,
    /// 引擎版本。新版 Basalt API 把版本号放在 engine 对象里、键名为 "engine"
    /// （如 "0.11.0"），用 alias 兼容该键；同时保留对 "version" 键的支持。
    #[serde(default, alias = "engine")] pub version: String,
    #[serde(default)] pub quant: String,
    // 投机解码参数（spec=草稿长度配置、mtp_max=多token预测上限、lookup=lookup decoding）
    #[serde(default)] pub spec: i64,
    #[serde(default, rename = "mtp_max")] pub mtp_max: i64,
    #[serde(default)] pub lookup: i64,
    #[serde(default, rename = "vram_free_mib")] pub vram_free_mib: i64,
    #[serde(default, rename = "expert_cache_mib")] pub expert_cache_mib: i64,
    #[serde(default, rename = "ram_experts_mib")] pub ram_experts_mib: i64,
}

/// models[] 条目：已加载模型的描述（id 与 engine.model 对应）
#[derive(Deserialize, Default, Clone)]
pub struct ModelInfo {
    #[serde(default)] pub id: String,
    #[serde(default)] pub architecture: ArchitectureInfo,
}

/// models[].architecture：模型能力声明（输入/输出模态等）
#[derive(Deserialize, Default, Clone)]
pub struct ArchitectureInfo {
    // 输入模态（如 ["text", "image"]），模型行徽章以此为准
    #[serde(default, rename = "input_modalities")] pub input_modalities: Vec<String>,
    #[serde(default, rename = "output_modalities")] pub output_modalities: Vec<String>,
}

#[derive(Deserialize, Default, Clone)]
pub struct LiveInfo {
    #[serde(default)] pub state: Option<String>,
    #[serde(default)] pub queued: i32,
    #[serde(default)] pub tok_s: Option<f64>,
    #[serde(default)] pub phase: Option<String>,
    #[serde(default, rename = "prefill_tok_s_mean")] pub prefill_tok_s_mean: Option<f64>,
}

#[derive(Deserialize, Default, Clone)]
pub struct RequestInfo {
    #[serde(default)] pub id: String,
    #[serde(default)] pub finish: String,
    #[serde(default, rename = "duration_s")] pub duration_s: f64,
    #[serde(default, rename = "prompt_tokens")] pub prompt_tokens: i64,
    #[serde(default)] pub reused: Option<i64>,
    #[serde(default, rename = "output_tokens")] pub output_tokens: i64,
    #[serde(default, rename = "prompt_ms")] pub prompt_ms: f64,
    #[serde(default, rename = "decode_tok_s")] pub decode_tok_s: f64,
    #[serde(default, rename = "hit_rate")] pub hit_rate: f64,
    #[serde(default, rename = "drafts_offered")] pub drafts_offered: i64,
    #[serde(default, rename = "drafts_accepted")] pub drafts_accepted: i64,
    #[serde(default, rename = "ttft_s")] pub ttft_s: f64,
    #[serde(default, rename = "draft_len")] pub draft_len: f64,
}

#[derive(Deserialize, Default, Clone)]
pub struct TotalsInfo {
    #[serde(default)] pub requests: i64,
    #[serde(default)] pub prompt: i64,
    #[serde(default)] pub written: i64, // web 端把它当 output 展示
    #[serde(default)] pub cost_usd: f64,
}

#[derive(Deserialize, Default, Clone)]
pub struct HardwareInfo {
    #[serde(default)] pub gpus: Vec<GpuInfo>,
    #[serde(default)] pub ram_used: i64,
    #[serde(default)] pub ram_total: i64,
}

#[derive(Deserialize, Default, Clone)]
pub struct GpuInfo {
    #[serde(default)] pub util: i32,
    #[serde(default)] pub temp: i32,
    #[serde(default)] pub power: f64,
    #[serde(default)] pub power_limit: Option<f64>,
    #[serde(default)] pub mem_used: i64,
    #[serde(default)] pub mem_total: i64,
}

// ── GET /api/logs/stream 的 data 结构 ──────────────────────────────

#[derive(Deserialize, Default)]
pub struct LogsPayload {
    #[serde(default)] pub lines: Vec<LogLine>,
}

#[derive(Deserialize, Default, Clone)]
pub struct LogLine {
    #[serde(default)] pub id: i64,
    #[serde(default)] pub t: f64,
    #[serde(default)] pub lvl: String,
    #[serde(default)] pub msg: String,
}

/// 新 token 的预填充速度 = (prompt - reused) / prompt_ms
pub fn compute_prefill(r: &RequestInfo) -> Option<f64> {
    if r.prompt_ms <= 0.0 {
        return None;
    }
    let fresh = r.prompt_tokens - r.reused.unwrap_or(0);
    if fresh > 0 {
        Some(fresh as f64 / (r.prompt_ms as f64 / 1000.0))
    } else {
        None
    }
}

pub fn k(v: i64) -> String {
    if v >= 1_000_000 {
        format!("{:.1}M", v as f64 / 1_000_000.0).replace(".0M", "M")
    } else if v >= 1_000 {
        format!("{:.1}K", v as f64 / 1_000.0).replace(".0K", "K")
    } else {
        v.to_string()
    }
}

/// 字节 → "x.xG"（显存/内存 占用·总共 展示）
pub fn gb(bytes: i64) -> String {
    format!("{:.1}G", bytes as f64 / 1_073_741_824.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_models_input_modalities() {
        // 复刻真实结构：models[].architecture.input_modalities（嵌套 + rename）
        let json = r#"{
            "engine": {"model": "Qwen4-35B-A3B"},
            "models": [{"id": "Qwen4-35B-A3B",
                        "architecture": {"input_modalities": ["text", "image"],
                                         "output_modalities": ["text"]}}]
        }"#;
        let snap: StateSnapshot = serde_json::from_str(json).unwrap();
        let m = snap
            .models
            .iter()
            .find(|m| m.id == snap.engine.model)
            .expect("应找到当前模型");
        assert_eq!(
            m.architecture.input_modalities,
            vec!["text".to_string(), "image".to_string()]
        );
    }

    #[test]
    fn parse_engine_version_from_engine_key() {
        // 复刻真实结构：版本号在 engine 对象里、键名为 "engine"（如 "0.11.0"）
        let json = r#"{
            "engine": {"model": "Qwen4-35B-A3B", "engine": "0.11.0",
                       "commit": "14a54d7236", "quant": "NVFP4"}
        }"#;
        let snap: StateSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snap.engine.version, "0.11.0");
        assert_eq!(snap.engine.quant, "NVFP4");
    }

    #[test]
    fn parse_engine_version_fallback_key() {
        // 兼容：若未来 API 改用 "version" 键也能解析
        let json = r#"{"engine": {"model": "m", "version": "1.2.3"}}"#;
        let snap: StateSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snap.engine.version, "1.2.3");
    }
}
