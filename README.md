# BasaltMind — Basalt 悬浮监控

一个轻量置顶悬浮窗，显示本机 Basalt 推理服务（默认 `http://127.0.0.1:8080`）的关键监控信息。
不开浏览器：直接订阅 Basalt 的 SSE 接口（`/api/state/stream`、`/api/logs/stream`），内存占用约 50-80 MB。

## 功能

- **关键指标**：模型名/量化/版本、运行状态（阶段、排队数）、decode / prefill 速度（实时或上次请求）、
  上下文占用、显存空闲 + 专家缓存分布（VRAM/RAM）、GPU 功耗/温度/利用率、前缀缓存命中率、Draft 接受率、上次请求摘要（TTFT 等）
- **折叠态**：标题栏上直接显示 decode / prefill 速度
- **底栏右侧**：累计 token 用量（请求数 · 输入 · 输出，与 web 端“总计”同口径）
- **设置**（展开时标题栏 ⚙）：服务地址、API 密钥（Bearer）、透明度滑块（即时预览）、刷新间隔滑块（0.5-4 秒，UI 重绘节流）
- **日志滚动条**：最新一条日志（error/warn 变色，悬停看最近 8 条；已过滤每秒一次的 `live |` 心跳）
- **窗口交互**：
  - 📌 置顶开关（默认开启）
  - ▾ 收起/展开（也可双击标题栏）
  - 标题栏拖动移动位置（位置会被记住）
  - ✕ 收进系统托盘（托盘图标双击 = 显示/隐藏）
  - 整体 70% 不透明度
- **断线自动重连**（指数退避，≤10s），Basalt 重启后自动恢复
- **开机自启**：默认开启，可在托盘菜单里开关（写 `HKCU\...\Run`，无需管理员）
- 单实例：重复启动会提示并退出

## 构建与运行

```powershell
# 开发运行
dotnet run -c Release

# 发布单文件 exe（放到哪都行，开机自启路径以实际运行的 exe 为准）
dotnet publish -c Release -r win-x64 --self-contained false -p:PublishSingleFile=true
```

## 托盘菜单

显示 / 隐藏 · 窗口置顶 · 开机自启 · 退出

## 配置

`%APPDATA%\BasaltMind\settings.json`（置顶、收起、自启、窗口位置、服务地址、API 密钥、透明度、刷新间隔）。删除该文件即恢复默认。

## 图标

`assets/basalt.ico` 由 `tools/gen_icon.py` 生成，改设计后运行 `python tools/gen_icon.py` 重新生成。

## 已知边界

- 服务地址默认 `http://127.0.0.1:8080`，可在设置窗口改。
- “上次”行的数据来自 `requests[0]`（最近一次完成的请求）；正在生成的请求显示在“状态”行与实时速度大数字里。
- 内存约 110-160MB（私有工作集）：空 WPF 应用基线就约 90MB，属 .NET+WPF 框架税，详见对话讨论。
