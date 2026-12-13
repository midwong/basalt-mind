// decode 速度趋势图：纯 CPU 光栅化（软件渲染路线），只占一张小位图的内存。
// 绘制「面积渐变填充 + 折线 + 末端呼吸光点」，数据来自环形缓冲。
use std::sync::Mutex;

const N: usize = 72; // 采样点数（约 72s @1Hz）

static HIST: Mutex<Vec<f32>> = Mutex::new(Vec::new());
static SMOOTH_MAX: Mutex<f32> = Mutex::new(1.0);

/// 推入一个采样（无数据时推 0）。
pub fn push(v: f32) {
    let mut h = HIST.lock().unwrap();
    if h.len() >= N {
        h.remove(0);
    }
    h.push(v);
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

/// 生成 w×h 的 GPU 温度迷你折线（固定量程 30~100°C，颜色由调用方给定）。
pub fn build_temp(w: u32, h: u32, c: (u8, u8, u8)) -> Vec<u8> {
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let hist = TEMPS.lock().unwrap();
    let n = hist.len();
    if n < 2 || w < 4 || h < 4 {
        return buf;
    }
    let top = 1.0f32;
    let bot = (h - 1) as f32;
    let span = bot - top;
    let lo = 30.0f32;
    let hi = 100.0f32;
    let mut prev: Option<f32> = None;
    for x in 0..w {
        let t = x as f32 / (w - 1) as f32;
        let pos = t * (n as f32 - 1.0);
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(n - 1);
        let f = pos - i0 as f32;
        let v = hist[i0] * (1.0 - f) + hist[i1] * f;
        let nv = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let y = bot - nv * span;
        let yi = y as i32;
        match prev {
            Some(py) => {
                let pyi = py as i32;
                let steps = (yi - pyi).abs().max(1);
                for s in 0..=steps {
                    let yy = pyi + (yi - pyi) * s / steps;
                    px(&mut buf, w, x, yy as u32, (c.0, c.1, c.2, 255));
                    if (yy + 1) < h as i32 {
                        px(&mut buf, w, x, (yy + 1) as u32, (c.0, c.1, c.2, 160));
                    }
                }
            }
            None => {
                px(&mut buf, w, x, yi as u32, (c.0, c.1, c.2, 255));
                if (yi + 1) < h as i32 {
                    px(&mut buf, w, x, (yi + 1) as u32, (c.0, c.1, c.2, 160));
                }
            }
        }
        prev = Some(y);
    }
    buf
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

/// 生成 w×h 的 RGBA 位图。phase∈[0,1) 用于光点呼吸；accent 为线/面积主色。
pub fn build(w: u32, h: u32, phase: f32, accent: (u8, u8, u8)) -> Vec<u8> {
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
    let raw_max = hist.iter().cloned().fold(0.0f32, f32::max).max(1.0);
    {
        let mut sm = SMOOTH_MAX.lock().unwrap();
        *sm = *sm * 0.85 + raw_max * 0.15;
        if *sm < raw_max {
            *sm = raw_max;
        }
    }
    let ymax = *SMOOTH_MAX.lock().unwrap();

    let value_at = |t: f32| -> f32 {
        let pos = t * (n as f32 - 1.0);
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(n - 1);
        let f = pos - i0 as f32;
        hist[i0] * (1.0 - f) + hist[i1] * f
    };

    // 逐列画面积 + 折线
    let mut last_y = bot;
    for x in 0..w {
        let t = x as f32 / (w - 1) as f32;
        let v = value_at(t);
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