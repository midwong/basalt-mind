using System.Text.Json.Serialization;

namespace BasaltMind;

// ── GET /api/state/stream 的 data 结构 ──────────────────────────────

public sealed class StateSnapshot
{
    [JsonPropertyName("slots")] public List<SlotInfo> Slots { get; set; } = [];
    [JsonPropertyName("engine")] public EngineInfo Engine { get; set; } = new();
    [JsonPropertyName("live")] public LiveInfo Live { get; set; } = new();
    [JsonPropertyName("requests")] public List<RequestInfo> Requests { get; set; } = [];
    [JsonPropertyName("totals")] public TotalsInfo? Totals { get; set; }
    [JsonPropertyName("hardware")] public HardwareInfo? Hardware { get; set; }
}

/// <summary>服务启动以来的累计用量（web 端 totals.line 的口径）。</summary>
public sealed class TotalsInfo
{
    [JsonPropertyName("since")] public double Since { get; set; }
    [JsonPropertyName("requests")] public long Requests { get; set; }
    [JsonPropertyName("prompt")] public long Prompt { get; set; }
    [JsonPropertyName("reused")] public long Reused { get; set; }
    [JsonPropertyName("written")] public long Written { get; set; } // web 端把它当 output 展示
    [JsonPropertyName("cost_usd")] public double CostUsd { get; set; }
}

public sealed class HardwareInfo
{
    [JsonPropertyName("gpus")] public List<GpuInfo> Gpus { get; set; } = [];
    [JsonPropertyName("cpu")] public double Cpu { get; set; }
    [JsonPropertyName("ram_used")] public long RamUsed { get; set; }
    [JsonPropertyName("ram_total")] public long RamTotal { get; set; }
}

public sealed class GpuInfo
{
    [JsonPropertyName("index")] public int Index { get; set; }
    [JsonPropertyName("util")] public int Util { get; set; }
    [JsonPropertyName("temp")] public int Temp { get; set; }
    [JsonPropertyName("power")] public double Power { get; set; }
    [JsonPropertyName("power_limit")] public double PowerLimit { get; set; }
    [JsonPropertyName("mem_used")] public long MemUsed { get; set; }
    [JsonPropertyName("mem_total")] public long MemTotal { get; set; }
}

public sealed class SlotInfo
{
    [JsonPropertyName("id")] public int Id { get; set; }
    [JsonPropertyName("is_processing")] public bool IsProcessing { get; set; }
    [JsonPropertyName("state")] public string State { get; set; } = "";
    [JsonPropertyName("tok_s")] public double TokS { get; set; }
    [JsonPropertyName("ctx_used")] public long CtxUsed { get; set; }
    [JsonPropertyName("n_ctx")] public long NCtx { get; set; }
}

public sealed class EngineInfo
{
    [JsonPropertyName("model")] public string Model { get; set; } = "";
    [JsonPropertyName("version")] public string Version { get; set; } = "";
    [JsonPropertyName("quant")] public string Quant { get; set; } = "";
    [JsonPropertyName("kv")] public string Kv { get; set; } = "";
    [JsonPropertyName("max_context")] public long MaxContext { get; set; }
    [JsonPropertyName("vram_free_mib")] public long VramFreeMib { get; set; }
    [JsonPropertyName("expert_cache_mib")] public long ExpertCacheMib { get; set; }
    [JsonPropertyName("ram_experts_mib")] public long RamExpertsMib { get; set; }
    [JsonPropertyName("expert_total")] public long ExpertTotal { get; set; }
}

/// <summary>当前正在跑（或最近一个）请求的实时状态。</summary>
public sealed class LiveInfo
{
    [JsonPropertyName("state")] public string? State { get; set; }
    [JsonPropertyName("queued")] public int Queued { get; set; }
    [JsonPropertyName("prompt_tokens")] public long? PromptTokens { get; set; }
    [JsonPropertyName("generated")] public long? Generated { get; set; }
    [JsonPropertyName("elapsed_s")] public double? ElapsedS { get; set; }
    [JsonPropertyName("tok_s")] public double? TokS { get; set; }
    [JsonPropertyName("phase")] public string? Phase { get; set; }
    [JsonPropertyName("prefill_tok_s_mean")] public double? PrefillTokSMean { get; set; }
}

/// <summary>最近一次完成的请求（requests[0] 为最新）。</summary>
public sealed class RequestInfo
{
    [JsonPropertyName("id")] public string Id { get; set; } = "";
    [JsonPropertyName("finish")] public string Finish { get; set; } = "";
    [JsonPropertyName("duration_s")] public double DurationS { get; set; }
    [JsonPropertyName("prompt_tokens")] public long PromptTokens { get; set; }
    [JsonPropertyName("reused")] public long? Reused { get; set; }
    [JsonPropertyName("output_tokens")] public long OutputTokens { get; set; }
    [JsonPropertyName("prompt_ms")] public double PromptMs { get; set; }
    [JsonPropertyName("decode_tok_s")] public double DecodeTokS { get; set; }
    [JsonPropertyName("hit_rate")] public double HitRate { get; set; }
    [JsonPropertyName("drafts_offered")] public long DraftsOffered { get; set; }
    [JsonPropertyName("drafts_accepted")] public long DraftsAccepted { get; set; }
    [JsonPropertyName("ttft_s")] public double TtftS { get; set; }
    [JsonPropertyName("draft_len")] public double DraftLen { get; set; }
}

// ── GET /api/logs/stream 的 data 结构 ──────────────────────────────

public sealed class LogsPayload
{
    [JsonPropertyName("lines")] public List<LogLine> Lines { get; set; } = [];
}

public sealed class LogLine
{
    [JsonPropertyName("id")] public long Id { get; set; }
    [JsonPropertyName("t")] public double T { get; set; }
    [JsonPropertyName("src")] public string Src { get; set; } = "";
    [JsonPropertyName("lvl")] public string Lvl { get; set; } = "";
    [JsonPropertyName("msg")] public string Msg { get; set; } = "";
}
