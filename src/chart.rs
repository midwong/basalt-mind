// decode 速度趋势图：纯 CPU 光栅化（软件渲染路线），只占一张小位图的内存。
// 绘制「面积渐变填充 + 折线 + 末端呼吸光点」，数据来自环形缓冲。
// x 轴按真实时间（毫秒）定位：图表匀速滚动、与采样时刻抖动无关；值不变时
// 采样共线，曲线即水平直线。
use std::sync::Mutex;

const N: usize = 72; // 温度采样点数（温度柱状条用）

// 趋势图：x 轴跨越的时间窗（ms）。采样按时间戳定位，窗口内匀速左移。
const WINDOW_MS: u64 = 72_000;
// 右缘延迟（ms）：右缘对应「此刻往前这么多」，最新采样在右缘外侧待命、于一个
// 采样间隔内平滑滑入，避免新采样到来时末端光点突跳（约 1s 延迟换零跳变）。
const EDGE_DELAY_MS: u64 = 1_000;
// 裁剪余量（ms）：丢弃过老采样时在左缘外多留一段，防止边界抖动。
const PRUNE_MARGIN_MS: u64 = 2_000;

// 趋势图采样：(时间戳 ms, 值)，按时间戳升序。
static HIST: Mutex<Vec<(u64, f32)>> = Mutex::new(Vec::new());
static SMOOTH_MAX: Mutex<f32> = Mutex::new(1.0);

/// 推入一个采样（无数据时推 0），带当前时刻（ms）。丢弃已滑出左缘的采样。
pub fn push(v: f32, now_ms: u64) {
    let mut h = HIST.lock().unwrap();
    h.push((now_ms, v));
    let cutoff = now_ms.saturating_sub(EDGE_DELAY_MS + WINDOW_MS + PRUNE_MARGIN_MS);
    while h.first().map(|&(t, _)| t < cutoff).unwrap_or(false) {
        h.remove(0);
    }
    // 安全上限：异常增长时兜底裁剪（正常 ~1Hz 下约 75 条）
    const MAX_SAMPLES: usize = 300;
    let len = h.len();
    if len > MAX_SAMPLES {
        h.drain(0..len - MAX_SAMPLES);
    }
}

static TEMPS: Mutex<Vec<f32>> = Mutex::new(Vec::new());

/// 推入一个 GPU 温度采样。
pub fn push_temp(v: f32) {
    let mut h = TEMPS.lock().unwrap();
    if h.len() >= N {
        h.remove(0);
    }
    h.push(v);
}

/// 生成 w×h 的 GPU 温度柱状条：每根柱高度随温度、颜色随温度
/// （蓝→青→琥珀→橙→红，类天气预报热色）。数据来自 TEMPS 环形缓冲。
pub fn build_temp_bars(w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let hist = TEMPS.lock().unwrap();
    let n = hist.len();
    if n < 1 || w < 4 || h < 4 {
        return buf;
    }
    let slot = w as f32 / n as f32; // 每根柱占的槽宽
    let bar_w = ((slot * 0.68) as u32).max(1); // 柱宽（留间隙）
    let lo = 35.0f32;
    let hi = 85.0f32;
    let min_h = 2.0f32;
    let max_h = h as f32 - 1.0;
    let bottom = h as f32 - 1.0;
    for i in 0..n {
        let t = hist[i];
        let norm = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
        let bh = min_h + norm * (max_h - min_h);
        let col = temp_color(t);
        let x0 = (i as f32 * slot) as u32; // floor
        let y_top = (bottom - bh).max(0.0) as u32;
        for x in x0..(x0 + bar_w).min(w) {
            for y in y_top..h {
                px(&mut buf, w, x, y, (col.0, col.1, col.2, 255));
            }
        }
    }
    buf
}

/// 温度 → 颜色：冷蓝 → 青 → 琥珀 → 橙 → 热红（分段线性插值）。
fn temp_color(t: f32) -> (u8, u8, u8) {
    let stops: [(f32, (u8, u8, u8)); 5] = [
        (35.0, (70, 140, 215)),
        (50.0, (95, 190, 205)),
        (62.0, (245, 185, 90)),
        (72.0, (255, 140, 70)),
        (85.0, (255, 82, 72)),
    ];
    if t <= stops[0].0 {
        return stops[0].1;
    }
    if t >= stops[4].0 {
        return stops[4].1;
    }
    for i in 0..4 {
        let (t0, c0) = stops[i];
        let (t1, c1) = stops[i + 1];
        if t >= t0 && t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return (
                (c0.0 as f32 + (c1.0 as f32 - c0.0 as f32) * f) as u8,
                (c0.1 as f32 + (c1.1 as f32 - c0.1 as f32) * f) as u8,
                (c0.2 as f32 + (c1.2 as f32 - c0.2 as f32) * f) as u8,
            );
        }
    }
    stops[4].1
}

fn px(buf: &mut [u8], w: u32, x: u32, y: u32, c: (u8, u8, u8, u8)) {
    if x >= w || y >= buf.len() as u32 / 4 {
        return;
    }
    let i = (y * w + x) as usize * 4;
    // 与已有像素做 straight-alpha 混合
    let (cr, cg, cb, ca) = c;
    let a = ca as f32 / 255.0;
    let da = buf[i + 3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    buf[i] = ((cr as f32 * a + buf[i] as f32 * da * (1.0 - a)) / out_a).min(255.0) as u8;
    buf[i + 1] = ((cg as f32 * a + buf[i + 1] as f32 * da * (1.0 - a)) / out_a).min(255.0) as u8;
    buf[i + 2] = ((cb as f32 * a + buf[i + 2] as f32 * da * (1.0 - a)) / out_a).min(255.0) as u8;
    buf[i + 3] = (out_a * 255.0).min(255.0) as u8;
}

/// 占用/热度 → 颜色：冷蓝 → 青 → 琥珀 → 橙 → 热红（分段线性插值）。
/// 上下文圆环弧段渐变与中心文字共用此色标（占用越高越暖）。
pub fn usage_heat(f: f32) -> (u8, u8, u8) {
    let stops: [(f32, (u8, u8, u8)); 5] = [
        (0.00, (96, 165, 230)),
        (0.40, (94, 200, 190)),
        (0.62, (246, 186, 92)),
        (0.80, (255, 142, 72)),
        (1.00, (255, 84, 74)),
    ];
    let f = f.clamp(0.0, 1.0);
    if f <= stops[0].0 {
        return stops[0].1;
    }
    if f >= stops[4].0 {
        return stops[4].1;
    }
    for i in 0..4 {
        let (t0, c0) = stops[i];
        let (t1, c1) = stops[i + 1];
        if f >= t0 && f <= t1 {
            let g = (f - t0) / (t1 - t0);
            return (
                (c0.0 as f32 + (c1.0 as f32 - c0.0 as f32) * g) as u8,
                (c0.1 as f32 + (c1.1 as f32 - c0.1 as f32) * g) as u8,
                (c0.2 as f32 + (c1.2 as f32 - c0.2 as f32) * g) as u8,
            );
        }
    }
    stops[4].1
}

/// 生成 w×h 的上下文圆环（donut）：底环 + 已用弧段。
/// frac∈[0,1] 为占用比例；弧段从正上方开始顺时针。
/// 已用弧为渐变色：起点冷蓝 → 末端随占用升高过渡到琥珀/橙/热红
/// （占用越高，弧段越暖，尖端即“反应高占用”的颜色）。
pub fn build_ring(w: u32, h: u32, frac: f32) -> Vec<u8> {
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    if w < 8 || h < 8 {
        return buf;
    }
    let cf = frac.clamp(0.0, 1.0);
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let min_dim = (w.min(h)) as f32;
    let stroke = (min_dim * 0.14).max(3.0);
    let r_outer = min_dim / 2.0 - 1.0;
    let r_mid = r_outer - stroke / 2.0;
    let half = stroke / 2.0;
    let tau = std::f32::consts::PI * 2.0;
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let d_ring = (dist - r_mid).abs();
            if d_ring > half + 1.0 {
                continue;
            }
            // 从正上方顺时针的角度（0..tau）
            let mut a = dx.atan2(-dy);
            if a < 0.0 {
                a += tau;
            }
            let frac_ang = a / tau;
            // 缘抗锯齿
            let edge = (half + 0.5 - d_ring).clamp(0.0, 1.0);
            if frac_ang <= cf {
                // 渐变：热度值 = 弧上角度分数（起点冷蓝 → 尖端占用热色）
                let c = usage_heat(frac_ang);
                px(&mut buf, w, x, y, (c.0, c.1, c.2, (255.0 * edge) as u8));
            } else {
                // 底环（淡）
                px(&mut buf, w, x, y, (235, 235, 242, (38.0 * edge) as u8));
            }
        }
    }
    buf
}

/// 连接状态「链路」图：左节点 — 连接线 — 右节点，三态同构（同一构图，仅线型/颜色/动效不同）。
/// 画布 (w,h) 为底栏完整物理尺寸；link_h 为链路主体物理高度——链路在画布中垂直居中，
/// 上下留透明边距，可直接放入布局自动居中。
/// state: 0=未连接（中性灰/空心端点/断线，静止）
///      1=连接中（品牌蓝/空心端点/虚线 + 沿路径流动点，phase 循环）
///      2=已连接（成功绿/实心端点/实线，phase∈[0,1] 驱动一次性淡入闭合）
pub fn build_link(w: u32, h: u32, link_h: u32, state: u32, phase: f32) -> Vec<u8> {
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    if w < 12 || h < 8 || link_h < 5 {
        return buf;
    }
    let wf = w as f32;
    let hf = h as f32;
    let lh = link_h as f32;
    let cy = hf / 2.0;
    let r = lh * 0.26; // 端点半径
    let margin = lh * 0.08;
    let lx = r + margin; // 左端点圆心
    let rx = wf - r - margin; // 右端点圆心
    let x1 = lx + r * 0.85; // 连接线起点（略嵌入端点）
    let x2 = rx - r * 0.85; // 连接线终点
    let len = (x2 - x1).max(1.0);
    let mid = (x1 + x2) / 2.0;
    let th = lh * 0.13; // 连接线粗
    let half_th = th / 2.0;
    let nstroke = lh * 0.13; // 空心端点描边宽

    // 三态主色（统一母版：仅线型/颜色/动效不同）
    let (cr, cg, cb) = match state {
        0 => (138u8, 143u8, 152u8), // #8A8F98 中性灰
        1 => (47u8, 111u8, 237u8),  // #2F6FED 品牌蓝
        _ => (31u8, 157u8, 85u8),   // #1F9D55 成功绿
    };
    let p = phase.clamp(0.0, 1.0);
    // 断口缺口：未连接=固定缺口；连接中/已连接=无缺口
    let gap = if state == 0 { len * 0.34 } else { 0.0 };
    // 已连接一次性淡入（0.25→1.0）；未连接/连接中恒全亮
    let fade = if state == 2 { 0.25 + 0.75 * p } else { 1.0 };

    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let mut a = 0.0f32;

            // ── 端点：已连接=实心圆，未连接/连接中=空心描边 ──
            let dl = ((fx - lx).powi(2) + (fy - cy).powi(2)).sqrt();
            let dr = ((fx - rx).powi(2) + (fy - cy).powi(2)).sqrt();
            if state == 2 {
                a = a
                    .max((r + 0.5 - dl).clamp(0.0, 1.0))
                    .max((r + 0.5 - dr).clamp(0.0, 1.0));
            } else {
                a = a
                    .max((nstroke * 0.5 + 0.5 - (dl - r).abs()).clamp(0.0, 1.0))
                    .max((nstroke * 0.5 + 0.5 - (dr - r).abs()).clamp(0.0, 1.0));
            }

            // ── 连接线 ──
            let dy = (fy - cy).abs();
            if dy <= half_th + 1.0 && fx >= x1 - 0.5 && fx <= x2 + 0.5 {
                let in_gap = gap > 0.5 && (fx - mid).abs() < gap * 0.5;
                if !in_gap {
                    let mut la = (half_th + 0.5 - dy).clamp(0.0, 1.0);
                    if state == 1 {
                        // 虚线（半透明）
                        let period = lh * 0.32;
                        let pos = fx - x1;
                        if pos - (pos / period).floor() * period > period * 0.5 {
                            la = 0.0;
                        } else {
                            la *= 0.55;
                        }
                    }
                    a = a.max(la);
                }
            }

            // ── 连接中：沿路径流动的点（两端淡入淡出避免循环跳变生硬）──
            if state == 1 {
                let dot_x = x1 + p * len;
                let dot_r = th * 1.2;
                let dd = ((fx - dot_x).powi(2) + (fy - cy).powi(2)).sqrt();
                let edge = (p * 8.0).min(1.0) * ((1.0 - p) * 8.0).min(1.0);
                a = a.max((dot_r + 0.5 - dd).clamp(0.0, 1.0) * edge);
            }

            if a > 0.004 {
                let alpha = (a * fade * 255.0).round().clamp(0.0, 255.0) as u8;
                px(&mut buf, w, x, y, (cr, cg, cb, alpha));
            }
        }
    }
    buf
}

/// 生成 w×h 的 RGBA 位图。phase∈[0,1) 用于光点呼吸；accent 为线/面积主色；
/// now_ms 为当前时刻（ms）：x 轴按真实时间定位（匀速滚动、与采样抖动无关），
/// 右缘对应 now - EDGE_DELAY_MS（最新采样在右缘外侧待命、平滑滑入）。
pub fn build(w: u32, h: u32, phase: f32, accent: (u8, u8, u8), now_ms: u64) -> Vec<u8> {
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let hist = HIST.lock().unwrap();
    let n = hist.len();
    if n < 2 || w < 4 || h < 8 {
        return buf;
    }
    let top = 3.0f32;
    let bot = (h - 5) as f32;
    let span = bot - top;

    // 平滑纵轴上限，避免刻度跳动
    let raw_max = hist.iter().map(|&(_, v)| v).fold(0.0f32, f32::max).max(1.0);
    {
        let mut sm = SMOOTH_MAX.lock().unwrap();
        *sm = *sm * 0.85 + raw_max * 0.15;
        if *sm < raw_max {
            *sm = raw_max;
        }
    }
    let ymax = *SMOOTH_MAX.lock().unwrap();

    // 时间轴定位：右缘 t_right = now - 延迟，左缘 t_left = t_right - 窗口。
    // 像素 x 对应时刻 t = t_left + (x/(w-1))·窗口；取值对采样做分段线性插值，
    // 首/末采样之外水平延伸（值不变即直线）。位置纯由真实时间决定 → 滚动匀速，
    // 与采样时刻抖动无关，彻底消除旧「scroll 随每次推入归零」的锯齿卡顿。
    let window = WINDOW_MS as f64;
    let t_right = now_ms.saturating_sub(EDGE_DELAY_MS) as f64;
    let t_left = t_right - window;
    let denom = (w - 1) as f64;
    let t_first = hist[0].0 as f64;
    let t_last = hist[n - 1].0 as f64;
    let value_at_x = |x: u32| -> f32 {
        let t = t_left + (x as f64 / denom) * window;
        if t <= t_first {
            return hist[0].1;
        }
        if t >= t_last {
            return hist[n - 1].1;
        }
        // 采样按时间升序且稀疏（~1Hz），线性扫描定位 t 所落区间
        let mut i = 0usize;
        while i + 1 < n && (hist[i + 1].0 as f64) <= t {
            i += 1;
        }
        let (ta, va) = hist[i];
        let (tb, vb) = hist[i + 1];
        let dt = tb.saturating_sub(ta).max(1) as f64;
        let f = (((t - ta as f64) / dt) as f32).clamp(0.0, 1.0);
        va + (vb - va) * f
    };

    // 逐列画面积 + 折线
    let mut last_y = bot;
    for x in 0..w {
        let v = value_at_x(x);
        let y = bot - (v / ymax) * span;
        // 面积：从曲线向下渐变填充
        let ytop = y.max(top) as i32;
        for yy in ytop..(bot as i32) {
            let frac = (yy - ytop) as f32 / span.max(1.0);
            let a = (86.0 * (1.0 - frac)).max(0.0) as u8;
            px(&mut buf, w, x, yy as u32, (accent.0, accent.1, accent.2, a));
        }
        // 折线（2px，更亮）
        px(&mut buf, w, x, ytop as u32, (accent.0, accent.1, accent.2, 255));
        px(&mut buf, w, x, (ytop + 1) as u32, (accent.0, accent.1, accent.2, 200));
        last_y = y;
    }

    // 末端呼吸光点
    let gx = (w - 1) as f32;
    let gy = last_y;
    let pulse = 0.5 + 0.5 * (phase * 2.0 * std::f32::consts::PI).sin();
    let r = 4.0 + 3.0 * pulse;
    let gy_i = gy as i32;
    for dy in -(r as i32)..=(r as i32) {
        for dx in -(r as i32)..=(r as i32) {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 > r * r {
                continue;
            }
            let fall = 1.0 - (d2 / (r * r));
            let a = (110.0 * fall * (0.5 + 0.5 * pulse)) as u8;
            let x = gx as i32 + dx;
            let y = gy_i + dy;
            if x >= 0 && (x as u32) < w && y >= 0 && (y as u32) < h {
                px(&mut buf, w, x as u32, y as u32, (accent.0, accent.1, accent.2, a));
            }
        }
    }
    // 中心实心点
    let cr = 2.0;
    for dy in -(cr as i32)..=(cr as i32) {
        for dx in -(cr as i32)..=(cr as i32) {
            if dx * dx + dy * dy <= (cr * cr) as i32 {
                let x = gx as i32 + dx;
                let y = gy_i + dy;
                if x >= 0 && (x as u32) < w && y >= 0 && (y as u32) < h {
                    px(&mut buf, w, x as u32, y as u32, (255, 255, 255, 230));
                }
            }
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 将 RGB（顶向下）写为 24 位 BMP（底向上 BGR、行 4 字节对齐），供设计预览。
    fn save_bmp(path: &std::path::Path, rgb: &[u8], w: u32, h: u32) {
        let row_bytes = ((w * 3 + 3) / 4) * 4;
        let mut rows = Vec::new();
        for y in (0..h).rev() {
            let mut row = Vec::with_capacity(row_bytes as usize);
            for x in 0..w {
                let i = ((y * w + x) as usize) * 3;
                row.push(rgb[i + 2]);
                row.push(rgb[i + 1]);
                row.push(rgb[i]);
            }
            row.resize(row_bytes as usize, 0);
            rows.extend_from_slice(&row);
        }
        let file_size = 54 + rows.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(file_size as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&rows);
        std::fs::write(path, out).unwrap();
    }

    /// 渲染链路图三态预览（垂直堆叠）：未连接 / 连接中×3 / 已连接×2。
    #[test]
    fn preview_link_states() {
        let scale = 4.0f32;
        let cw = (28.0 * scale) as u32;
        let ch = (26.0 * scale) as u32;
        let lh = (12.0 * scale) as u32;
        let bg = (21u8, 21u8, 28u8); // #15151C 应用背景
        let states = [
            (0u32, 0.0f32), // 未连接
            (1, 0.25),      // 连接中
            (1, 0.50),
            (1, 0.75),
            (2, 0.50),      // 已连接（淡入中）
            (2, 1.00),      // 已连接（完成）
        ];
        let gap = 10u32;
        let total_h = states.len() as u32 * ch + (states.len() as u32 - 1) * gap;
        let mut sheet = vec![0u8; (cw * total_h) as usize * 3];
        for c in sheet.chunks_mut(3) {
            c[0] = bg.0;
            c[1] = bg.1;
            c[2] = bg.2;
        }
        for (idx, (state, phase)) in states.iter().enumerate() {
            let rgba = build_link(cw, ch, lh, *state, *phase);
            let y0 = idx as u32 * (ch + gap);
            for y in 0..ch {
                for x in 0..cw {
                    let si = ((y * cw + x) as usize) * 4;
                    let a = rgba[si + 3] as f32 / 255.0;
                    if a <= 0.0 {
                        continue;
                    }
                    let di = ((y0 + y) * cw + x) as usize * 3;
                    sheet[di] = (rgba[si] as f32 * a + bg.0 as f32 * (1.0 - a)).round() as u8;
                    sheet[di + 1] =
                        (rgba[si + 1] as f32 * a + bg.1 as f32 * (1.0 - a)).round() as u8;
                    sheet[di + 2] =
                        (rgba[si + 2] as f32 * a + bg.2 as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
        let path = std::env::temp_dir().join("link_preview.bmp");
        save_bmp(&path, &sheet, cw, total_h);
    }

    /// 时间轴滚动冒烟测试：不同 now_ms 不 panic、缓冲区尺寸正确，且曲线随时间
    /// 推移而改变（验证按真实时间匀速滚动生效）。
    #[test]
    fn build_time_scroll_smoke() {
        let w = 100u32;
        let h = 40u32;
        let base = 1_000_000u64;
        // 推入递增采样、每隔 1000ms 一个，形成斜坡曲线（n>=2 才会真正绘制）
        for i in 0..10 {
            push(i as f32, base + i * 1000);
        }
        let accent = (255u8, 122u8, 61u8);
        // now1：右缘恰对齐最新采样；now2：再推进 5000ms → 曲线应左移改变
        let now1 = base + 9 * 1000 + EDGE_DELAY_MS;
        let now2 = now1 + 5000;
        let a = build(w, h, 0.0, accent, now1);
        let b = build(w, h, 0.0, accent, now2);
        let size = (w * h * 4) as usize;
        assert_eq!(a.len(), size);
        assert_eq!(b.len(), size);
        assert_ne!(a, b, "不同 now_ms 应得到不同曲线（时间轴滚动生效）");
    }
}