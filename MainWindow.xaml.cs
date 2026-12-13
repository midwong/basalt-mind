using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;
using Button = System.Windows.Controls.Button;
using Application = System.Windows.Application;

namespace BasaltMind;

public partial class MainWindow : Window
{
    private static readonly Brush Green = Freeze(Color.FromRgb(0x5D, 0xE0, 0xA8));
    private static readonly Brush Amber = Freeze(Color.FromRgb(0xE5, 0xA5, 0x4A));
    private static readonly Brush Red = Freeze(Color.FromRgb(0xFF, 0x6B, 0x6B));
    private static readonly Brush Gray = Freeze(Color.FromRgb(0x84, 0x84, 0x8F));
    private static readonly Brush IdleDot = Freeze(Color.FromRgb(0x55, 0x55, 0x5F));
    private static readonly Brush LogGray = Freeze(Color.FromRgb(0x77, 0x77, 0x7F));

    private static Brush Freeze(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private readonly CancellationTokenSource _cts = new();
    private readonly Queue<(string Text, string Lvl)> _recentLogs = new();
    private static readonly Regex LogTimePrefix = new(@"^\d{2}-\d{2} \d{2}:\d{2}:\d{2}\s*", RegexOptions.Compiled);
    private readonly JsonSerializerOptions _json = new()
    {
        NumberHandling = JsonNumberHandling.AllowReadingFromString,
        PropertyNameCaseInsensitive = true,
    };

    // 流客户端（地址/密钥变更时整体重建）
    private SseClient? _stateClient;
    private SseClient? _logsClient;
    private CancellationTokenSource? _streamCts;

    // UI 节流：服务端约 1Hz 推送，刷新间隔可调
    private readonly DispatcherTimer _throttleTimer;
    private string? _pendingState;
    private DateTime _lastRender = DateTime.MinValue;

    private StateSnapshot? _snap;
    private RequestInfo? _lastRequest;
    private long _lastLogId;
    private bool _stateOk;
    private bool _busy;

    /// <summary>置顶/收起等状态变化后触发，供托盘菜单同步勾选。</summary>
    public event Action? UiStateChanged;

    public MainWindow()
    {
        InitializeComponent();
        LoadWindowIcon();

        var s = App.Settings;
        Topmost = s.Topmost;
        Opacity = Math.Clamp(s.Opacity, 0.3, 1.0);
        if (s.Left is int left && s.Top is int top)
        {
            Left = left;
            Top = top;
        }
        SyncTopmostBtn();
        if (s.Collapsed) ApplyCollapsed(true);

        _throttleTimer = new DispatcherTimer();
        _throttleTimer.Tick += ThrottleTick;

        Loaded += OnLoaded;
        Closed += OnClosed;
    }

    private void OnLoaded(object? sender, RoutedEventArgs e)
    {
        if (App.Settings.Left is null)
        {
            var wa = SystemParameters.WorkArea;
            Left = Math.Max(wa.Left, wa.Right - Width - 48);
            Top = Math.Max(wa.Top, wa.Top + 48);
        }
        StartStreams();
    }

    private void OnClosed(object? sender, EventArgs e)
    {
        _cts.Cancel();
        _streamCts?.Cancel();
        App.Settings.Left = (int)Left;
        App.Settings.Top = (int)Top;
        SettingsStore.Save(App.Settings);
    }

    // ── SSE 流生命周期 ─────────────────────────────────────────────

    private void StartStreams()
    {
        _streamCts?.Cancel();
        _streamCts = new CancellationTokenSource();
        var ct = _streamCts.Token;
        var base_ = App.Settings.BaseUrl.TrimEnd('/');
        var state = new SseClient(base_ + "/api/state/stream", App.Settings.ApiKey);
        var logs = new SseClient(base_ + "/api/logs/stream", App.Settings.ApiKey);

        state.OnEvent += (_, d) => Dispatcher.BeginInvoke(() => OnStateData(d));
        state.OnConnectionChanged += ok => Dispatcher.BeginInvoke(() =>
        {
            if (ReferenceEquals(state, _stateClient)) HandleConnection(ok);
        });
        logs.OnEvent += (_, d) => Dispatcher.BeginInvoke(() => HandleLogs(d));

        _stateClient = state;
        _logsClient = logs;
        _ = state.RunAsync(ct);
        _ = logs.RunAsync(ct);
    }

    /// <summary>设置保存后调用：透明度即时生效，地址/密钥变更则重建流。</summary>
    public void ApplySettings()
    {
        Opacity = Math.Clamp(App.Settings.Opacity, 0.3, 1.0);
        StartStreams();
    }

    // ── 数据：state 流（带节流） ───────────────────────────────────

    private void OnStateData(string data)
    {
        var interval = TimeSpan.FromMilliseconds(Math.Max(100, App.Settings.RefreshMs));
        var now = DateTime.Now;
        if (now - _lastRender >= interval)
        {
            _lastRender = now;
            HandleStateNow(data);
        }
        else
        {
            _pendingState = data;
            if (!_throttleTimer.IsEnabled)
            {
                _throttleTimer.Interval = interval - (now - _lastRender);
                _throttleTimer.Start();
            }
        }
    }

    private void ThrottleTick(object? sender, EventArgs e)
    {
        _throttleTimer.Stop();
        _lastRender = DateTime.Now;
        if (_pendingState is not null)
        {
            var d = _pendingState;
            _pendingState = null;
            HandleStateNow(d);
        }
    }

    private void HandleStateNow(string data)
    {
        try
        {
            _snap = JsonSerializer.Deserialize<StateSnapshot>(data, _json);
            if (_snap is null) return;
            Render();
        }
        catch
        {
            // 解析失败保留上一帧
        }
    }

    private void Render()
    {
        var snap = _snap;
        if (snap is null) return;
        var eng = snap.Engine;
        var live = snap.Live;

        // 最新完成的请求（requests[0]）
        if (snap.Requests.Count > 0 && snap.Requests[0].Id != _lastRequest?.Id)
            _lastRequest = snap.Requests[0];
        var last = _lastRequest;

        _busy = (live.State is not null && live.State != "idle") || snap.Slots.Any(x => x.IsProcessing);

        // 模型行
        bool hasModel = !string.IsNullOrWhiteSpace(eng.Model);
        ModelText.Text = hasModel ? eng.Model : "未加载模型";
        var metaParts = new List<string>();
        if (hasModel)
        {
            if (!string.IsNullOrWhiteSpace(eng.Quant)) metaParts.Add(eng.Quant);
            if (!string.IsNullOrWhiteSpace(eng.Version)) metaParts.Add("v" + eng.Version);
        }
        QuantText.Text = string.Join(" · ", metaParts);

        // 状态行
        StatusText.Text = _busy
            ? "生成中"
                + (string.IsNullOrEmpty(live.Phase) ? "" : " · " + live.Phase)
                + (live.Queued > 0 ? $" · 排队 {live.Queued}" : "")
            : live.Queued > 0 ? $"排队 {live.Queued}" : "空闲";
        StatusText.Foreground = _busy ? Green : Gray;
        UpdateStatusDot();

        // 速度：实时优先，否则显示上次请求
        double? decode = live.TokS is > 0 ? live.TokS : last?.DecodeTokS;
        DecodeText.Text = decode is > 0 ? decode.Value.ToString("0.0") : "-";
        DecodeHint.Text = decode is null
            ? "decode t/s"
            : live.TokS is > 0 ? "decode t/s · 实时" : "decode t/s · 上次";
        CollapsedDecode.Text = decode is > 0 ? decode.Value.ToString("0.0") : "-";

        double? prefill = live.PrefillTokSMean is > 0 ? live.PrefillTokSMean : ComputePrefillTokS(last);
        PrefillText.Text = prefill is > 0 ? prefill.Value.ToString("0") : "-";
        PrefillHint.Text = prefill is null
            ? "prefill t/s"
            : live.PrefillTokSMean is > 0 ? "prefill t/s · 实时" : "prefill t/s · 上次(新token)";
        CollapsedPrefill.Text = prefill is > 0 ? prefill.Value.ToString("0") : "-";

        // 上下文（取占用最高的 slot）
        var slot = snap.Slots.Count > 0 ? snap.Slots.OrderByDescending(x => x.CtxUsed).First() : null;
        CtxText.Text = slot is { NCtx: > 0 }
            ? $"{K(slot.CtxUsed)} / {K(slot.NCtx)} · {100.0 * slot.CtxUsed / slot.NCtx:0.0}%"
            : "-";

        // 显存 + 专家缓存分布
        var vram = $"空闲 {eng.VramFreeMib} MiB";
        if (eng.ExpertCacheMib > 0 || eng.RamExpertsMib > 0)
            vram += $" · 专家 {G(eng.ExpertCacheMib)}/{G(eng.RamExpertsMib)}";
        VramText.Text = vram;

        // GPU 功耗 / 温度 / 利用率（多卡时拼接）
        GpuText.Text = snap.Hardware?.Gpus is { Count: > 0 } gpus
            ? string.Join(" · ", gpus.Select(g => $"{g.Power:0} W · {g.Temp}°C · {g.Util}%"))
            : "-";

        // 前缀缓存命中 + Draft 接受率（上次请求）
        HitText.Text = last is null
            ? "-"
            : $"前缀 {last.HitRate * 100:0.0}%"
              + (last.DraftsOffered > 0
                  ? $" · Draft {100.0 * last.DraftsAccepted / last.DraftsOffered:0.0}% (均 {last.DraftLen:0.0})"
                  : "");

        // 上次请求摘要
        LastReqText.Text = last is null
            ? "-"
            : $"{K(last.OutputTokens)} tok · {last.DurationS:0.#}s · {last.Finish} · TTFT {last.TtftS:0.00}s";

        // 底栏：累计 token 用量（web 端口径：请求数 · 提示词 · 输出）
        TotalsText.Text = snap.Totals is { } t
            ? $"{t.Requests} req · in {K(t.Prompt)} · out {K(t.Written)}"
            : "";
    }

    /// <summary>新 token 的预填充速度 = (prompt - reused) / prompt_ms。</summary>
    private static double? ComputePrefillTokS(RequestInfo? r)
    {
        if (r is null || r.PromptMs <= 0) return null;
        double fresh = r.PromptTokens - (r.Reused ?? 0);
        return fresh > 0 ? fresh / (r.PromptMs / 1000.0) : null;
    }

    private static string K(long v) => v switch
    {
        >= 1_000_000 => $"{v / 1_000_000.0:0.#}M",
        >= 1_000 => $"{v / 1_000.0:0.#}K",
        _ => v.ToString(),
    };

    private static string G(long mib) => $"{mib / 1024.0:0.0}G";

    // ── 数据：logs 流 ──────────────────────────────────────────────

    private void HandleLogs(string data)
    {
        try
        {
            var payload = JsonSerializer.Deserialize<LogsPayload>(data, _json);
            if (payload?.Lines is null) return;

            string? latestText = null;
            string latestLvl = "info";
            foreach (var ln in payload.Lines)
            {
                if (ln.Id <= _lastLogId) continue;
                _lastLogId = ln.Id;
                if (ln.Msg.StartsWith("live |", StringComparison.Ordinal)) continue; // 每秒心跳太吵，速度看 state 流
                var msg = LogTimePrefix.Replace(ln.Msg, ""); // 引擎日志自带时间戳，剥掉避免双重时间
                var time = DateTimeOffset.FromUnixTimeSeconds((long)ln.T).LocalDateTime.ToString("HH:mm:ss");
                _recentLogs.Enqueue(($"{time}  {msg}", ln.Lvl));
                latestText = $"{time}  {msg}";
                latestLvl = ln.Lvl;
            }
            while (_recentLogs.Count > 80) _recentLogs.Dequeue();

            if (latestText is not null)
            {
                LogText.Text = latestText;
                LogText.Foreground = latestLvl switch
                {
                    "error" => Red,
                    "warn" => Amber,
                    _ => LogGray,
                };
                var recent = _recentLogs.ToArray();
                LogText.ToolTip = string.Join("\n", recent.Skip(Math.Max(0, recent.Length - 8)));
            }
        }
        catch
        {
            // 忽略坏消息
        }
    }

    // ── 连接状态 ───────────────────────────────────────────────────

    private void HandleConnection(bool ok)
    {
        _stateOk = ok;
        ConnText.Text = ok ? "● 已连接" : "● 离线 · 自动重连中…";
        ConnText.Foreground = ok ? Green : Red;
        UpdateStatusDot();
    }

    private void UpdateStatusDot()
    {
        StatusDot.Fill = !_stateOk ? Red : _busy ? Green : IdleDot;
    }

    // ── 交互 ───────────────────────────────────────────────────────

    public void ToggleTopmost()
    {
        Topmost = !Topmost;
        App.Settings.Topmost = Topmost;
        SettingsStore.Save(App.Settings);
        SyncTopmostBtn();
        UiStateChanged?.Invoke();
    }

    private void TopmostBtn_Click(object sender, RoutedEventArgs e) => ToggleTopmost();

    private void CollapseBtn_Click(object sender, RoutedEventArgs e)
        => ApplyCollapsed(Body.Visibility == Visibility.Visible);

    private void ApplyCollapsed(bool collapsed)
    {
        Body.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        FooterBar.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        CollapsedSpeeds.Visibility = collapsed ? Visibility.Visible : Visibility.Collapsed;
        SettingsBtn.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        CollapseBtn.Content = collapsed ? "▴" : "▾";
        App.Settings.Collapsed = collapsed;
        SettingsStore.Save(App.Settings);
    }

    private void SettingsBtn_Click(object sender, RoutedEventArgs e)
        => new SettingsWindow(this) { Owner = this }.ShowDialog();

    private void SyncTopmostBtn()
    {
        TopmostBtn.Opacity = Topmost ? 1.0 : 0.35;
        TopmostBtn.ToolTip = Topmost ? "取消置顶" : "窗口置顶";
    }

    private void CloseBtn_Click(object sender, RoutedEventArgs e) => Hide(); // 收进托盘

    private void TitleBar_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ChangedButton != MouseButton.Left) return;
        if (IsInsideButton(e.OriginalSource as DependencyObject)) return;

        if (e.ClickCount >= 2)
        {
            e.Handled = true;
            ApplyCollapsed(Body.Visibility == Visibility.Visible);
            return;
        }
        try { DragMove(); }
        catch (InvalidOperationException) { }
    }

    private static bool IsInsideButton(DependencyObject? d)
    {
        while (d is not null)
        {
            if (d is Button) return true;
            d = VisualTreeHelper.GetParent(d);
        }
        return false;
    }

    private void LoadWindowIcon()
    {
        try
        {
            var rs = Application.GetResourceStream(new Uri("/assets/basalt.ico", UriKind.Relative));
            if (rs is null) return;
            var bmp = new BitmapImage();
            bmp.BeginInit();
            bmp.StreamSource = rs.Stream;
            bmp.CacheOption = BitmapCacheOption.OnLoad;
            bmp.EndInit();
            Icon = bmp;
        }
        catch
        {
            // 图标加载失败不影响功能
        }
    }
}
