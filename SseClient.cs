using System.IO;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Text;

namespace BasaltMind;

/// <summary>
/// 极简 SSE 客户端：长连接读取 event/data，断线后指数退避自动重连（0.5s 起，封顶 10s）。
/// </summary>
public sealed class SseClient
{
    private readonly Uri _uri;
    private readonly HttpClient _http;

    /// <summary>收到一条完整消息：(event 名, data 内容)。</summary>
    public event Action<string, string>? OnEvent;

    /// <summary>连接状态变化：true=已连上，false=断开（将重连）。</summary>
    public event Action<bool>? OnConnectionChanged;

    public SseClient(string url, string? apiKey = null)
    {
        _uri = new Uri(url);
        _http = new HttpClient { Timeout = Timeout.InfiniteTimeSpan };
        _http.DefaultRequestHeaders.UserAgent.ParseAdd("BasaltMind/0.1");
        _http.DefaultRequestHeaders.Accept.ParseAdd("text/event-stream");
        _http.DefaultRequestHeaders.CacheControl = new CacheControlHeaderValue { NoCache = true };
        if (!string.IsNullOrWhiteSpace(apiKey))
            _http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", apiKey.Trim());
    }

    public async Task RunAsync(CancellationToken ct)
    {
        int backoffMs = 500;
        while (!ct.IsCancellationRequested)
        {
            bool gotData = false;
            try
            {
                using var resp = await _http.GetAsync(_uri, HttpCompletionOption.ResponseHeadersRead, ct);
                resp.EnsureSuccessStatusCode();
                using var stream = new StreamReader(await resp.Content.ReadAsStreamAsync(ct), Encoding.UTF8);

                string? eventName = null;
                var data = new StringBuilder();
                OnConnectionChanged?.Invoke(true);

                string? line;
                while (!ct.IsCancellationRequested && (line = await stream.ReadLineAsync(ct)) is not null)
                {
                    if (line.Length == 0)
                    {
                        if (data.Length > 0)
                        {
                            gotData = true;
                            OnEvent?.Invoke(eventName ?? "message", data.ToString());
                        }
                        eventName = null;
                        data.Clear();
                    }
                    else if (line[0] == ':')
                    {
                        // 心跳注释行，忽略
                    }
                    else if (line.StartsWith("event:", StringComparison.Ordinal))
                    {
                        eventName = line["event:".Length..].Trim();
                    }
                    else if (line.StartsWith("data:", StringComparison.Ordinal))
                    {
                        if (data.Length > 0) data.Append('\n');
                        data.Append(line["data:".Length..].TrimStart());
                    }
                    // 其余字段（id: / retry: 等）忽略
                }
                // 流被服务端关闭 → 落到下面重连
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested)
            {
                break;
            }
            catch
            {
                // 网络错误 / 服务未启动 → 重连
            }

            if (ct.IsCancellationRequested) break;
            OnConnectionChanged?.Invoke(false);
            if (gotData) backoffMs = 500; // 本次连上过并收到过数据，重置退避
            try { await Task.Delay(backoffMs, ct); }
            catch (OperationCanceledException) { break; }
            backoffMs = Math.Min(backoffMs * 2, 10_000);
        }
    }
}
