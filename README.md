# rs_dash

mqtt_dash 的 Rust 重写版：MQTT 运维面板（cpui 桌面应用，Windows 10/11，CPU 渲染）。

## 功能

- MQTT 连接/断开/自动重连（rumqttc），订阅管理与自动订阅 `{topic}/result`；
  订阅主题黑名单（支持 `#`/`+` 通配，命中消息不进日志/发现树/计数；日志右键可一键拉黑）
- 快捷命令面板：31 条内置 + 自定义命令 + 参数化发布 + `db/commands.json` 持久化
  （双击填充发布栏；带参数命令弹参数框；⚙ 管理支持编辑/上移/下移/收藏/删除）
- 消息日志：方向过滤、搜索筛选/高亮（▲▼ 跳转）、JSON 格式化、5000 条封顶、自动滚动、字号调节；
  可自由拖选文本（双击选词、三击选行、Ctrl+A 全选、Ctrl+C 复制选中内容，右键菜单「复制选中内容」）；
  右键消息可复制主题/载荷、填入发布栏、原样重发；单条 payload 64KB、总 payload 预算 16MB
  （超限提前淘汰最旧消息），折行文本只为可见消息按需生成，清空日志会释放缓存容量
- 发布栏：主题历史（20 条持久化）、payload 历史（内存 50 条，↑/↓ 浏览）、回声抑制；
  回车发布 / Ctrl+Enter 换行，空主题/空内容/未连接/delete_file 拦截均有提示
- 导出数据：JSON / CSV（UTF-8 BOM，可直接用 Excel 打开），含收发方向字段
- 主题发现：py_agent 三级菜单（厂别 → 群组 → 设备，点击复制主题并填充发布栏，悬停显示完整主题）；
  自动 hello 响应与回显不进消息日志，重新探测先清空旧树，手动发 `cmd:hello` 可解除该厂别过滤
- 状态栏：连接指示灯、时长、速率、订阅/消息/发送计数、主题/常用菜单（常用项悬停显示 payload 前 200 字符）
- `delete_file` 防误删：参数对话框与发布前双重拦截（受保护目录本身）
- 9 套主题（含 4 暗 5 亮，方角）、单实例、Ctrl+F 聚焦日志搜索框
- 窗口状态持久化（`db/ui_state.json`）：位置/大小/最大化、日志字号、发布栏高度
- 品牌标识：自绘标题栏与「关于软件」展示应用 Logo（内嵌 `assets/logo.png`，解码失败自动回退）

## 构建

工具链：`stable-x86_64-pc-windows-msvc`（cpui/winit 需 MSVC）+ VS 2022 Build Tools (C++)。
crates 镜像走 rsproxy.cn（见 `.cargo/config.toml`，同时启用 `+crt-static`）。

```powershell
cargo build --release               # 默认档：约 3.6 MB（体积最小）
cargo build --profile release-safe  # 稳妥档：约 5.0 MB，worker 线程 panic 仍能优雅提示
cargo test                          # 单元测试
```

体积档位说明：

| 档位 | 体积 | 说明 |
|---|---|---|
| `release`（默认，fat LTO + opt-level=z + panic=abort） | ≈3.6 MB（3,602,432 字节） | 渲染 CPU 约 +15%；**worker 线程 panic 直接退出进程**，不再弹「MQTT 线程已停止」 |
| `release-safe`（fat LTO + opt-level=s，panic 展开） | ≈5.0 MB（5,017,600 字节） | 行为与旧版一致：worker panic 会被 `catch_unwind` 转成提示框 |

体积控制：FTP 客户端（`src/ftp.rs`）、本地时间工具（`src/time_util.rs`）均为自实现，
不依赖 `suppaftp`/`regex`、`chrono`、`rand`；软件 ID 清单仅使用 FTP 拉取。

## 运行

工作目录需可写（自动创建 `db/`、`log/`、`Config.ini`）。
`db/topic_history.json`、`db/subscribe_config.json` 与 mqtt_dash 格式一致，可直接拷贝复用。
窗口位置/大小、最大化状态、日志字号与发布栏高度保存在 `db/ui_state.json`（可删除重置）。
`db/commands.json` 外层字段兼容，参数定义同时接受 mqtt_dash 的 `type`/`label` 形态
（`label` 不保留；本项目自身写回的是 `kind`）。若文件仍无法解析，启动时回落内置 31 条，
并把原文件备份为 `db/commands.json.bak`，避免后续命令变更覆盖用户数据。

环境变量 `RS_DASH_DEBUG=1` 开启 DEBUG 日志（日志同时写 `log/YYYYMMDD.log`）。

默认连接参数（连接对话框可改）：`10.89.65.196:1883`，keepalive 60，
用户名/密码 `52190675` / `52190675.`，客户端 ID `rs_dash_<12 hex>`。

## 结构

```
src/
  main.rs          应用装配：cpui 启动、事件桥、主题/字体、启动订阅恢复
  app.rs           RootApp（即时模式：标题栏 + 菜单栏 + 左命令面板 + 日志 + 发布栏 + 状态栏）
  theme.rs         9 套调色板 → cpui Theme 映射
  bridge.rs        MqttHandle/MqttEvent/MqttRequest（async-channel 桥）
  mqtt_worker.rs   独立 std 线程：内部 current-thread tokio + rumqttc
  state.rs         AppState（日志、统计、命令、订阅、草稿）
  commands.rs      31 条内置命令、参数解析/序列化、防误删判定
  discovery.rs     py/rs 双形态 hello 响应解析 + 发现树
  widgets/         status_bar / message_log / publish_bar / command_panel / dialogs / topic_search
examples/cpui_probe.rs        GUI 探针（cpui 能力验证）
tests/cpui_dialog_input.rs    对话框输入框的无头回归测试
tests/cpui_menu_tooltip.rs    菜单项 tooltip 的无头回归测试
docs/cpui-界面设计核对.md      与原 gpui 版的界面逐项核对
docs/superpowers/  设计文档与实施计划（含每步执行修正记录）
```

设计文档：`docs/superpowers/specs/2026-12-04-rs-dash-design.md`
实施计划：`docs/superpowers/plans/2026-12-04-rs-dash.md`
