# rs_dash

mqtt_dash 的 Rust 重写版：MQTT 运维面板（gpui-kit 桌面应用，Windows 10/11）。

## 功能

- MQTT 连接/断开/自动重连（rumqttc），订阅管理与自动订阅 `{topic}/result`
- 快捷命令面板：31 条内置 + 自定义命令 + 参数化发布 + `db/commands.json` 持久化
  （双击填充发布栏；带参数命令弹参数框；⚙ 管理支持编辑/上移/下移/收藏/删除）
- 消息日志：方向过滤、搜索筛选/高亮（▲▼ 跳转）、JSON 格式化、5000 条封顶、自动滚动、字号调节
- 发布栏：主题历史（20 条持久化）、payload 历史（内存 50 条，↑/↓ 浏览）、回声抑制
- 主题发现：py_agent + rs_agent 双兼容三级菜单（厂别 → 群组 → 设备，点击复制主题并填充发布栏）
- 状态栏：连接指示灯、时长、速率、订阅/消息/发送计数、主题/常用菜单
- `delete_file` 防误删：参数对话框与发布前双重拦截（受保护目录本身）
- 暗色主题、单实例、Ctrl+F 聚焦日志搜索框

## 构建

工具链：`stable-x86_64-pc-windows-msvc`（gpui-kit 强制 MSVC）+ VS 2022 Build Tools (C++)。
crates 镜像走 rsproxy.cn（见 `.cargo/config.toml`，同时启用 `+crt-static`）。

```powershell
cargo build --release   # target/x86_64-pc-windows-msvc/release/rs_dash.exe（静态 CRT，免 VC++ Redist）
cargo test              # 单元测试
```

## 运行

工作目录需可写（自动创建 `db/`、`log/`、`Config.ini`）。
`db/topic_history.json`、`db/subscribe_config.json` 与 mqtt_dash 格式一致，可直接拷贝复用。
`db/commands.json` 外层字段兼容，参数定义同时接受 mqtt_dash 的 `type`/`label` 形态
（`label` 不保留；本项目自身写回的是 `kind`）。若文件仍无法解析，启动时回落内置 31 条，
并把原文件备份为 `db/commands.json.bak`，避免后续命令变更覆盖用户数据。

环境变量 `RS_DASH_DEBUG=1` 开启 DEBUG 日志（日志同时写 `log/YYYYMMDD.log`）。

默认连接参数（连接对话框可改）：`10.89.65.196:1883`，keepalive 60，
用户名/密码 `52190675` / `52190675.`，客户端 ID `rs_dash_<12 hex>`。

## 结构

```
src/
  main.rs          应用装配：事件泵、1s 定时器、Ctrl+F 动作、启动订阅恢复
  app.rs           RootView（菜单栏 + 左命令面板 + 日志 + 发布栏 + 状态栏）
  bridge.rs        MqttHandle/MqttEvent/MqttRequest（async-channel 桥）
  mqtt_worker.rs   独立 std 线程：内部 current-thread tokio + rumqttc
  state.rs         AppState（日志、统计、命令、订阅、草稿）
  commands.rs      31 条内置命令、参数解析/序列化、防误删判定
  discovery.rs     py/rs 双形态 hello 响应解析 + 发现树
  widgets/         status_bar / message_log / publish_bar / command_panel / dialogs
docs/superpowers/  设计文档与实施计划（含每步执行修正记录）
```

设计文档：`docs/superpowers/specs/2026-12-04-rs-dash-design.md`
实施计划：`docs/superpowers/plans/2026-12-04-rs-dash.md`
