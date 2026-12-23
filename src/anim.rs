// 数据平滑层：把「数据到达（1Hz）」与「画面渲染（30fps）」解耦。
//
// 背景：引擎状态经 SSE 约每秒到达一次，若直接在到达瞬间写 UI，所有数字会
// 「一秒一跳」，观感卡顿。本模块引入指数平滑：render_state（1Hz）只更新
// 「目标值」，30fps 动画定时器每帧把「显示值」向目标缓动，数字便「滑」过去。
//
// 指数平滑帧率无关：cur += (target - cur) × (1 - e^(-dt/τ))
// τ 为时间常数（秒），约 τ 时间内完成 63% 逼近、3τ 完成 95%。

/// 单个指数平滑器：显示值向目标值缓动。
pub struct Smooth {
    cur: f32,
    target: f32,
    init: bool,
}

impl Smooth {
    pub fn new() -> Self {
        Self { cur: 0.0, target: 0.0, init: false }
    }

    /// 设置目标值。首次（或 reset 后）直接跳到目标，避免从 0 缓动上来。
    pub fn set(&mut self, v: f32) {
        self.target = v;
        if !self.init {
            self.cur = v;
            self.init = true;
        }
    }

    /// 清除初始化状态：值从 None 重新出现时调用，下次 set 会直接跳到位。
    pub fn reset(&mut self) {
        self.init = false;
    }

    /// 推进一帧，返回当前显示值。dt 为帧间隔（秒），tau 为时间常数（秒）。
    pub fn step(&mut self, dt: f32, tau: f32) -> f32 {
        if !self.init {
            return self.cur;
        }
        let k = 1.0 - (-dt / tau).exp();
        self.cur += (self.target - self.cur) * k;
        // 足够接近时直接吸附，避免无限逼近的浮点尾巴
        if (self.target - self.cur).abs() < 1e-4 {
            self.cur = self.target;
        }
        self.cur
    }

    pub fn cur(&self) -> f32 {
        self.cur
    }
}

/// 动画状态：全部平滑目标/当前值 + 图表滚动时序。
/// render_state（1Hz，写目标）与动画定时器（30fps，推进 + 写 UI）共享。
/// 两者都在 Slint 事件循环（主线程）里跑，Mutex 无实际争用。
///
/// 只平滑「最显眼且单值」的数据：decode/prefill 大数字、上下文圆环弧。
/// GPU/显存/内存行可能含多卡拼接，保持 1Hz 精确值，避免平滑引入回退。
pub struct AnimState {
    pub decode: Smooth,   // decode t/s
    pub prefill: Smooth,  // prefill t/s
    pub ctx_frac: Smooth, // 上下文占用比例 [0,1]（驱动圆环弧）

    // 存在性标志：对应值为 None 时显示 "-"，并 reset 平滑器
    pub has_decode: bool,
    pub has_prefill: bool,

    // 趋势图滚动：最近一次推入采样的时刻（ms）与推入间隔（ms）。
    // 滚动进度 = (now - last_push) / push_interval，∈[0,1]，驱动曲线平滑左移。
    pub last_push_ms: u64,
    pub push_interval_ms: u64,
}

impl AnimState {
    pub fn new() -> Self {
        Self {
            decode: Smooth::new(),
            prefill: Smooth::new(),
            ctx_frac: Smooth::new(),
            has_decode: false,
            has_prefill: false,
            last_push_ms: 0,
            push_interval_ms: 1000,
        }
    }

    /// 推进所有平滑器一帧。dt 秒、tau 时间常数秒。
    pub fn step_all(&mut self, dt: f32, tau: f32) {
        self.decode.step(dt, tau);
        self.prefill.step(dt, tau);
        self.ctx_frac.step(dt, tau);
    }

    /// 趋势图滚动进度 [0,1]：距上次推入采样过去了多久（相对推入间隔）。
    pub fn scroll(&self, now_ms: u64) -> f32 {
        let interval = self.push_interval_ms.max(1) as u64;
        let elapsed = now_ms.saturating_sub(self.last_push_ms);
        ((elapsed as f32) / (interval as f32)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 指数平滑：从 0 出发向 100 缓动，应单调上升且逐步逼近目标。
    #[test]
    fn smooth_converges_to_target() {
        let mut s = Smooth::new();
        s.set(100.0); // 首次直接跳到 100
        assert_eq!(s.cur(), 100.0);

        // reset 后重新从低值缓动：先设 0（init），再设目标 100
        let mut s = Smooth::new();
        s.set(0.0);
        assert_eq!(s.cur(), 0.0);
        s.set(100.0);
        // dt=0.033, tau=0.14 → k≈0.21，一步后约 21
        let v = s.step(0.033, 0.14);
        assert!(v > 0.0 && v < 100.0, "一步后应在 (0,100) 之间，实际 {v}");
        // 连续推进应单调逼近 100
        let mut prev = v;
        for _ in 0..200 {
            let v = s.step(0.033, 0.14);
            assert!(v >= prev - 1e-6, "应单调不减");
            prev = v;
        }
        assert!((s.cur() - 100.0).abs() < 0.01, "最终应收敛到 100，实际 {}", s.cur());
    }

    /// reset 后下次 set 应直接跳到位（不从旧值缓动）。
    #[test]
    fn smooth_reset_snaps() {
        let mut s = Smooth::new();
        s.set(50.0);
        s.step(0.033, 0.14);
        s.reset();
        s.set(80.0); // reset 后首次 set → 直接跳到 80
        assert_eq!(s.cur(), 80.0);
    }

    /// scroll：距上次推入的时间占比，应被钳制在 [0,1]。
    #[test]
    fn scroll_clamped() {
        let mut a = AnimState::new();
        a.last_push_ms = 1000;
        a.push_interval_ms = 1000;
        assert_eq!(a.scroll(1000), 0.0); // 刚推入
        assert_eq!(a.scroll(1500), 0.5); // 半个间隔
        assert_eq!(a.scroll(2000), 1.0); // 一个间隔
        assert_eq!(a.scroll(5000), 1.0); // 超过间隔钳制到 1
        assert_eq!(a.scroll(500), 0.0); // now < last_push 钳制到 0
    }
}