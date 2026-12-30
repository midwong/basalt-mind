# BasaltMind-rs

用 **Rust + Slint** 完全复刻 WPF 版 `basaltMind` 的桌面悬浮监控面板，目标是极低的内存占用。
面板常驻屏幕一角，实时显示 Basalt 推理服务的 decode / prefill 速度、GPU 状态与累计用量。

<img width="534" height="512" alt="image" src="https://github.com/user-attachments/assets/4ac569b4-7251-4791-9a04-527e1e5900d1" />
<img width="256" height="36" alt="image" src="https://github.com/user-attachments/assets/43fc8978-3e6a-4202-a03e-a4b16437231e" />
<img width="56" height="56" alt="image" src="https://github.com/user-attachments/assets/00bcd135-8c62-46d6-bdc7-d16124471cf4" />
<img width="122" height="110" alt="image" src="https://github.com/user-attachments/assets/57197b77-2c4b-4576-b1fd-bc118e3ded90" />
<img width="132" height="107" alt="image" src="https://github.com/user-attachments/assets/689e6ec6-77f7-4f03-8d48-a775c5e44115" />


## 特性

- **极低内存**：软件渲染（CPU 光栅化），Private 约 5 MB（详见下文）。
- **无边框悬浮窗**：可拖动、置顶、收进托盘、位置记忆、单实例互斥。
- **双击收球**：标题区双击循环切换 展开 → 折叠 → 小球 → 折叠；小球就地展开、靠边自动让位。
- **趋势图**：展开态内置 decode 速度趋势面积图（CPU 光栅化、仅一张小位图，低内存），
  带末端呼吸光点动效，忙/闲自动换色。
- **上下文进度条 / GPU 温度趋势**：上下文占用进度条随占用变色（蓝→橙→红）；
  GPU 温度以细条趋势线呈现（<60° 蓝 / ≥60° 橙 / ≥80° 红），同样 CPU 光栅化、极省内存。
- **实时数据**：直连 Basalt SSE 接口，decode / prefill / GPU / 日志走马灯；标题栏显示引擎版本（新版 API `engine.version`）。
- **功耗面板**：显存/内存/GPU/CPU/整机功耗一览。GPU 功耗为 SSE 实测值；CPU 按型号 TDP × 实时占用率推算（GetSystemTimes，不走 WMI），内存/硬盘/风扇/屏幕按容量与分辨率档位估算。
- **设置面板**：服务地址、API 密钥、透明度（实时预览）、刷新间隔、启动脚本（.cmd / .bat / .ps1）+ 手动启动/卸载按钮。
- **托盘与自启**：托盘双击显隐、右键菜单；开机自启默认关闭（避免与 WPF 版冲突）。

## 内存实测

| 版本 | Private | Working Set |
|---|---|---|
| WPF 版 | ~157 MB | ~229 MB |
| 本版（软件渲染） | **~5 MB** | **~22 MB** |

关键取舍：使用 `renderer-software`（CPU 光栅化）而非默认 `renderer-femtovg`（OpenGL）。
femtovg 会带上 NVIDIA 驱动上下文，Private 直接涨到 ~66 MB。本面板全是平面圆角矩形 +
文字，CPU 渲染毫无压力，因此坚持软件渲染以换取极低内存。

## 构建 / 运行

环境依赖：

- rustup + Rust（需 MSVC 工具链，slint / winit 链接需要）
- MSVC Build Tools 2022（`build.bat` 会自动加载 `vcvars64.bat`）

```bat
:: 一键构建（自动加载 MSVC vcvars64）
cmd /c build.bat build --release
```

产物：`target\release\basalt_mind_rs.exe`（单文件，双击即可运行）。

## 交互

- **拖动**：标题栏空白处按住 = 移动窗口。
- **双击循环**：在「设置按钮左侧」的标题区（含 Basalt 标题、折叠速度条）双击：
  展开 → 折叠 → 小球 → 折叠。
- **小球**：径向渐变球体（中心最不透明、向边缘渐透明），中间只显示 Decode 速度，
  沿用橙（忙）/ 白（闲）配色；球出现在双击位置，双击就地展开成 bar，靠左右边缘时
  水平向内挪动让 bar 完整显示（上下不调整）。
- **标题栏按钮**：⚙ 设置、📌 置顶、▾/▴ 折叠、✕ 收进托盘。
- **托盘**：双击 = 显示/隐藏；右键菜单 = 显示隐藏 / 置顶 / 开机自启 / 退出。

## 数据源

与 WPF 版相同，直连 Basalt 的 SSE 接口（不抓网页 DOM）：

- `GET /api/state/stream`（event: state，~1Hz）
- `GET /api/logs/stream`（event: logs，过滤心跳、剥引擎自带时间戳）

自写 TCP + HTTP chunked 解码器，指数退避重连（0.5s → 10s 封顶）。

## 代码结构

| 文件 | 职责 |
|---|---|
| `ui/app.slint` | 全部 UI（自绘滑块、StatRow / IconButton / SmallBtn 组件） |
| `src/sse.rs` | SSE 客户端（chunked 解码、重连） |
| `src/state.rs` | 状态 JSON 解析 + 派生字段（prefill 等） |
| `src/settings.rs` | 设置持久化 + 注册表自启 |
| `src/launcher.rs` | 引擎启动脚本管理（cmd/ps1 拉起、进程树安全卸载、启动状态机） |
| `src/icon.rs` | 程序化生成应用/托盘图标 |
| `src/main.rs` | Win32 手写 FFI（托盘/置顶/拖动/互斥）+ 渲染接线 |

## 本地数据

- 设置文件：`%APPDATA%\BasaltMindRs\settings.json`（与 WPF 版目录隔离）
- 开机自启：`HKCU\...\Run\BasaltMindRs`（默认关闭）
- 单实例互斥：`Local\BasaltMindRs.SingleInstance`
