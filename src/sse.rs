use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::Sender;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// SSE 读超时：引擎状态/日志流心跳约 1 次/秒（实测 ~1.1Hz），连续 30s 收不到任何
/// 数据即判定为半开死连接（网络静默断开 / 引擎进程被杀但 TCP 未正常关闭），主动
/// 断开并触发重连，避免面板停留在「已连接」却永远收不到数据的假死状态。
const SSE_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// 流消息：状态流 / 日志流 / 状态流连接与否
pub enum StreamMsg {
    State(String),
    Logs(String),
    Conn(bool),
}

/// 解析 http://host[:port]/path
fn parse_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(80)),
        None => (authority.to_string(), 80),
    };
    Some((host, port, path.to_string()))
}

/// 带 chunked 解码的行读取器
struct Decoded<R: Read> {
    inner: BufReader<R>,
    chunked: bool,
    pending: Vec<u8>,
    chunk_left: usize,
    chunk_left_known: bool,
    await_crlf: bool,
    eof: bool,
}

impl<R: Read> Decoded<R> {
    fn read_line(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(p) = self.pending.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.pending.drain(..=p).collect();
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(line));
            }
            if self.eof {
                return Ok(None);
            }
            if self.chunked {
                if self.await_crlf {
                    // 吃掉 chunk 数据后面的 \r\n
                    let mut tmp = Vec::new();
                    self.inner.read_until(b'\n', &mut tmp)?;
                    self.await_crlf = false;
                    self.chunk_left_known = false;
                    continue;
                }
                if !self.chunk_left_known {
                    let mut tmp = Vec::new();
                    let n = self.inner.read_until(b'\n', &mut tmp)?;
                    if n == 0 {
                        self.eof = true;
                        continue;
                    }
                    let s = String::from_utf8_lossy(&tmp);
                    let s = s.split(';').next().unwrap_or("0").trim().to_string();
                    self.chunk_left = usize::from_str_radix(&s, 16).unwrap_or(0);
                    self.chunk_left_known = true;
                    if self.chunk_left == 0 {
                        self.eof = true; // trailers 忽略
                    }
                    continue;
                }
                if self.chunk_left == 0 {
                    self.await_crlf = true;
                    continue;
                }
            }
            let cap = if self.chunked { self.chunk_left } else { 65536 };
            let mut tmp = vec![0u8; cap.min(65536)];
            let n = self.inner.read(&mut tmp)?;
            if n == 0 {
                self.eof = true;
                continue;
            }
            if self.chunked {
                self.chunk_left -= n;
            }
            self.pending.extend_from_slice(&tmp[..n]);
        }
    }
}

/// 后台线程：长连接读 SSE，断线指数退避重连。stop 置 true 后退出。
pub fn spawn(
    base_url: String,
    api_key: String,
    tx: Sender<StreamMsg>,
    is_logs: bool,
    stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let Some((host, port, base_path)) = parse_url(&base_url) else {
            // 地址解析失败：上报未连接，避免底栏停留在旧状态
            if !is_logs {
                let _ = tx.send(StreamMsg::Conn(false));
            }
            return;
        };
        // base_url 只给根地址，流端点必须自己拼（WPF 版同款）
        let base_path = base_path.trim_end_matches('/');
        let endpoint = if is_logs {
            "/api/logs/stream"
        } else {
            "/api/state/stream"
        };
        let path = format!("{base_path}{endpoint}");
        let mut backoff = Duration::from_millis(500);
        while !stop.load(Ordering::Relaxed) {
            let got_data = match connect_once(
                &host,
                port,
                &path,
                &api_key,
                is_logs,
                &tx,
                &stop,
            ) {
                Ok(got) => got,
                Err(_) => false,
            };
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // 本轮连接结束（出错/断开/非 200）：上报未连接，随后退避重试
            if !is_logs {
                let _ = tx.send(StreamMsg::Conn(false));
            }
            if got_data {
                backoff = Duration::from_millis(500);
            }
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    });
}

fn connect_once(
    host: &str,
    port: u16,
    path: &str,
    api_key: &str,
    is_logs: bool,
    tx: &Sender<StreamMsg>,
    stop: &Arc<AtomicBool>,
) -> std::io::Result<bool> {
    let stream = TcpStream::connect((host, port))?;
    let mut stream = stream;
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n"
    );
    if !api_key.is_empty() {
        req.push_str(&format!("Authorization: Bearer {api_key}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes())?;

    // 读超时：半开连接（对端静默消失）时 read 会永久阻塞，设超时使其返回错误，
    // 由外层 spawn 的重连循环接管。此处直接把原 stream 交给 BufReader（不再 try_clone），
    // 确保超时设置作用于实际读取的流。
    stream.set_read_timeout(Some(SSE_READ_TIMEOUT))?;
    let mut reader = BufReader::new(stream);
    // 状态行
    let mut status = Vec::new();
    reader.read_until(b'\n', &mut status)?;
    let status_s = String::from_utf8_lossy(&status);
    if !status_s.starts_with("HTTP/1.1 200") && !status_s.starts_with("HTTP/1.0 200") {
        return Ok(false);
    }
    // 状态流建立成功：上报已连接
    if !is_logs {
        let _ = tx.send(StreamMsg::Conn(true));
    }
    // 头
    let mut chunked = false;
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let s = String::from_utf8_lossy(&line).trim().to_lowercase();
        if s.is_empty() {
            break;
        }
        if let Some(v) = s.strip_prefix("transfer-encoding:") {
            chunked = v.contains("chunked");
        }
    }

    let mut dec = Decoded {
        inner: reader,
        chunked,
        pending: Vec::new(),
        chunk_left: 0,
        chunk_left_known: false,
        await_crlf: false,
        eof: false,
    };

    let mut got = false;
    let mut event_name = String::new();
    let mut data = String::new();
    while !stop.load(Ordering::Relaxed) {
        let Some(line) = dec.read_line()? else { break };
        got = true;
        let s = String::from_utf8_lossy(&line).to_string();
        if s.is_empty() {
            if !data.is_empty() {
                let msg = if is_logs {
                    StreamMsg::Logs(std::mem::take(&mut data))
                } else {
                    StreamMsg::State(std::mem::take(&mut data))
                };
                let _ = event_name;
                let _ = tx.send(msg);
            }
            data.clear();
            event_name.clear();
        } else if let Some(v) = s.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(v.trim_start());
        } else if let Some(v) = s.strip_prefix("event:") {
            event_name = v.trim().to_string();
        }
        // 其余（id: / retry: / 注释）忽略
    }
    Ok(got)
}
