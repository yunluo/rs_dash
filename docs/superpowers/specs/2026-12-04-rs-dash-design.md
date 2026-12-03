# rs_dash 设计文档（mqtt_dash 的 Rust 重写版）

日期：2026-12-04
状态：已批准（设计评审通过）
参考项目：`D:\Python_Work\mqtt_dash`（PyQt5 版 MQTT 运维面板）
关联项目：`D:\Python_Work\rs_agent`（Rust 版边缘代理）、`D:\Python_Work\py_agent`（Python 版边缘代理）

---

## 1. 背景与目标

mqtt_dash 是运维办公端的 MQTT 面板：通过 MQTT 连接 broker、下发 `cmd:` 远程运维命令给边缘代理、查看命令结果与消息日志、按厂别/群组/设备三级发现在线代理。技术栈为 PyQt5 + paho-mqtt。

rs_dash 是其 Rust 重写版，目标：

- **单个 exe**，低内存占用，Windows 10/11 运行免 VC++ Redist（静态 CRT）
- 技术栈 **gpui-kit**（gpui + gpui-component + 默认资源包，longbridge 出品）+ **rumqttc**
- **同时兼容 py_agent 与 rs_agent** 两代边缘代理：主题发现/订阅/命令下发两套主题层级并存
- 运行数据格式与 mqtt_dash 完全兼容（`Config.ini`、`db/commands.json`、`db/topic_history.json`、`db/subscribe_config.json`），可直接拷贝现有 `db/` 复用
- 工具链使用国内镜像（rsproxy.cn）

## 2. 需求决策记录

| 决策点 | 结论 |
|---|---|
| 项目位置 | 新建 `D:\Python_Work\rs_dash` 独立项目（与 py_agent/rs_agent 平级，对称于 mqtt_dash 独立于 py_agent） |
| 兼容代理 | 同时兼容 py_agent + rs_agent（探测/订阅两套主题层级，发现树带 appid 徽标） |
| UI 框架 | gpui-kit 0.12（`component` + `assets` 默认特性），全组件复用 gpui-component |
| 架构方案 | 方案 A：独立 MQTT std 线程 + async-channel 双向桥接 UI，无全局重运行时 |
| 工具链 | rustup stable **MSVC**（gpui-kit 官方明确不支持 GNU 工具链）+ VS 2022 Build Tools（C++ 工作负载）；rustup/cargo 走 rsproxy.cn 镜像 |
| v1 范围 | 核心 + 主题发现（见 §3） |
| 主题外观 | v1 仅暗色（对齐 mqtt_dash 默认），亮/暗切换放 v2 |

## 3. v1 功能范围

**包含**：

1. MQTT 连接/断开、rumqttc 内建自动重连、连接对话框（host/port/keepalive/client_id/用户名/密码）
2. 订阅管理对话框（任意主题、`#` 全订、取消订阅单个/全部）
3. 快捷命令面板：31 条内置命令 + 自定义命令（增/删/改/上移/下移/收藏）+ 参数化发布（string/number/combo，`{param}` 占位符替换）+ `db/commands.json` 持久化
4. 消息日志：方向过滤（所有/已接收/已发送）、Payload 关键词搜索（筛选模式 + 高亮模式，▲▼ 上下导航）、JSON 格式化开关、自动滚动开关、字号 8–24、5000 条封顶、清空日志
5. 发布栏：主题下拉（历史 20 持久化、输入即过滤）、payload 编辑（Enter 发布 / Shift+Enter 换行、↑↓ 浏览历史 50 条内存）、QoS 固定 0、发送 echo 抑制（2s）
6. 状态栏：连接指示灯、服务器地址、client_id、时长、速率（5s 滑动窗口）、订阅/消息/发送计数、版本
7. 主题发现：连接成功自动探测，三级菜单（厂别 → 群组 → 设备，py/rs 徽标区分），点击复制 topic 并填充发布栏
8. 常用(n) 收藏命令菜单（状态栏）
9. 暗色主题（gpui-component Theme）、Microsoft YaHei 字体
10. 单实例保护（CreateMutexW）

**暂缓到 v2**：亮/暗主题切换、JSON/CSV 导出、FTP 软件 ID 菜单、截图按钮、主题搜索对话框（Ctrl+Shift+F）、查看日志菜单、全屏显示、QoS 选择 UI。

## 4. 环境搭建（国内镜像）

### 4.1 rustup（MSVC 目标）

```powershell
$env:RUSTUP_DIST_SERVER = "https://rsproxy.cn"
$env:RUSTUP_UPDATE_ROOT = "https://rsproxy.cn/rustup"
# 下载 https://rsproxy.cn/rustup-init.exe，默认 stable-x86_64-pc-windows-msvc
```

环境变量写入用户级（`setx`）。注意：**gpui-kit 官方要求 MSVC 工具链，不支持 GNU**（与 rs_agent 的 GNU 选择不同，这是 UI 框架的硬性约束）。

### 4.2 Visual Studio Build Tools

命令行静默安装 VS 2022 Build Tools + "Desktop development with C++" 工作负载（含 MSVC 编译器与 Windows SDK）：

```powershell
# vs_BuildTools.exe --quiet --wait --norestart --nocache `
#   --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended
```

### 4.3 项目内配置

`.cargo/config.toml`：

```toml
[source.crates-io]
replace-with = 'rsproxy-sparse'

[source.rsproxy-sparse]
registry = "sparse+https://rsproxy.cn/index/"

[registries.rsproxy]
index = "sparse+https://rsproxy.cn/index/"

[net]
git-fetch-with-cli = true
```

`rust-toolchain.toml`：

```toml
[toolchain]
channel = "stable"
targets = ["x86_64-pc-windows-msvc"]
```

### 4.4 构建产物

- `target/release/rs_dash.exe`；`[profile.release]`：`lto = "thin"`、`strip = true`、`codegen-units = 1`
- MSVC 目标 + `-C target-feature=+crt-static` 静态链接 CRT → 单 exe 免 VC++ Redist

## 5. 架构设计（方案 A）

### 5.1 线程模型

```
┌────────────────────────────────────────────────────────────┐
│ rs_dash 进程                                                │
│                                                            │
│ main 线程: gpui Application::run → 窗口 + UI 事件循环         │
│                                                            │
│ UI 桥接任务 (cx.spawn):                                     │
│   await 事件通道 → 更新 AppState → cx.notify() 重绘           │
│   ├─ 1s 定时任务: 刷新状态栏 时长/速率(5s 滑动窗口)             │
│   └─ UI→MQTT 请求 (async-channel):                          │
│      Connect/Disconnect/Publish/Subscribe/Unsubscribe       │
│                                                            │
│ mqtt 线程 (std, 独立):                                       │
│   ├─ 内部 current-thread tokio runtime                      │
│   ├─ rumqttc AsyncClient + EventLoop.poll() 循环             │
│   │    (rumqttc 内建断线自动重连退避; 手动断开 → disconnect + 退出) │
│   ├─ 连接成功 → 自动订阅发现主题(§6) + 订阅配置恢复             │
│   ├─ 连接成功 → 探测: 向 {f}/py_agent、{f}/rs_agent            │
│   │    发布 cmd:hello（每厂别一条，共 10 条）                  │
│   └─ MQTT→UI 事件 (async-channel):                          │
│      Connected/Disconnected/MessageReceived/ThreadDead      │
└────────────────────────────────────────────────────────────┘
```

与 mqtt_dash 的对应关系：paho 回调 → Qt 信号桥接 改为 async-channel → gpui spawn 任务。内存封顶约定全部保留：

- 消息日志 5000 条封顶（历史/显示双层同步裁剪）
- 发布 echo 抑制：(topic, payload) 2s 窗口内去重
- 速率统计：恒为 ~5 秒滑动窗口
- 发现树/去重集合：断线清空，重连重新发现

### 5.2 模块结构

```
src/
├── main.rs               # 入口：单实例检查 → logger/db 目录初始化 → gpui 启动
├── app.rs                # 主窗口 + 布局（菜单栏/三分区/状态栏）
├── state.rs              # AppState（gpui Global/Model）：连接状态、计数、发现树、命令列表
├── bridge.rs             # MqttHandle + async-channel 桥接 + UI 事件任务
├── mqtt_worker.rs        # mqtt 线程：tokio 单线程 runtime + rumqttc eventloop + 请求分发
├── discovery.rs          # 探测发布、响应解析、三级树构建（纯逻辑，可单测）
├── commands.rs           # 31 内置命令注册表、commands.json 读写、{param} 替换（纯逻辑，可单测）
├── config.rs             # Config.ini（rust-ini，UTF-8 BOM 兼容）
├── store.rs              # db/*.json 读写（topic_history/subscribe_config）
├── echo_filter.rs        # 发布 echo 抑制（纯逻辑，可单测）
├── logger.rs             # log 门面 + 自实现 appender：控制台 + log/ 按天文件
├── single_instance.rs    # CreateMutexW（名称含 exe 路径 hash）
└── widgets/
    ├── command_panel.rs  # 左侧命令列表 + 添加/管理
    ├── message_log.rs    # 日志区（过滤/搜索高亮/JSON 格式化/封顶）
    ├── publish_bar.rs    # 发布栏（主题历史/payload 历史）
    ├── status_bar.rs     # 状态栏 + 发现菜单 + 常用菜单
    └── dialogs.rs        # 连接/订阅管理/命令编辑/参数设置/关于
```

## 6. 双代理兼容（发现与订阅协议）

| | py_agent（存量） | rs_agent（新） |
|---|---|---|
| 探测广播主题 | `{f}/py_agent` | `{f}/rs_agent` |
| 探测 payload | `cmd:hello`（两代通用，前缀大小写不敏感） | 同左 |
| 响应主题 | `{f}/py_agent/result` | `{f}/rs_agent/{群组}/{设备}/result` |
| 连接后自动订阅 | `{f}/py_agent/result` (qos0) | `{f}/rs_agent/+/+/result` (qos0) |

- `f` ∈ {ha01, ha02, ha03, ha05, rpcb}（厂别列表内置，Config.ini 可覆盖）
- 响应判定：payload 为 JSON 且 `filename` 与探测 payload 相等（大小写不敏感）且含 `client_id`
- 设备主题解析：响应主题去掉 `/result` 后均为 4 段 `{f}/{app}/{群组}/{设备}`；py_agent 的 `client_id = "{群组}/{设备}"` 与 rs_agent 的 `{群组}/{eqpid}_{ip}` 解析方式一致
- 发现树 `{厂别: {群组: [(显示名, 完整主题, appid)]}}`，显示名 = 设备段，去重集合防重复
- 实时发现：任何首段命中已知厂别前缀且不以 `/result` 结尾的收到的消息，其设备主题也进树（等价 mqtt_dash `_add_topic_to_discovery`）
- 发布成功且 `subscribe_result=true` → 自动订阅 `{topic}/result`（已订阅则跳过）
- 断线清空发现树；手动重新触发（工具→主题发现）重新探测
- 发现菜单重建防抖 300ms，懒构建（打开菜单时从缓存树渲染）

## 7. UI 设计

### 7.1 布局（1200×800，Microsoft YaHei，暗色）

```
┌ 菜单栏: 程式(关于/退出) · 连接(MQTT连接/断开/订阅管理) · 工具(主题发现) ┐
├──────────┬───────────────────────────────────────────┤
│ 命令面板  │  消息日志                                   │
│ (260-400)│  [所有|已接收|已发送] [搜索🔍 ▲▼ N/M]        │
│ 31条命令  │  [12-04 10:00:00] ← topic                  │
│ + 添加    │  payload (搜索词黄底高亮/当前项橙底)          │
│ ⚙ 管理    │  ────────────────────────                  │
│          │  [自动滚动☑] [JSON格式化☐] [清空] [字号 8-24] │
│          ├───────────────────────────────────────────┤
│          │  发布栏: 主题▼(历史20,输入过滤) [发布] [取消]  │
│          │         payload 编辑区                       │
├──────────┴───────────────────────────────────────────┤
│ ● host:port 客户端:{id} │ 主题▾ 常用(n)▾ │ 时长 速率 订阅 消息 发送 v版本 │
└───────────────────────────────────────────────────────┘
```

- 左右分区：命令面板宽 260–400 可拖拽；右侧上下分区：日志（伸展）+ 发布栏（80–120）
- 日志格式：`[YYYY-MM-DD HH:MM:SS] →|← {topic}\n{payload}\n` + 50 字符分隔线（→ 已发送，← 已接收）
- 搜索：筛选模式（隐藏不匹配，显示 `筛选: N 条`）/ 高亮模式（黄底高亮、当前项橙底、▲▼ 导航、Enter/Shift+Enter、`N/M 个匹配`），Ctrl+F 呼出、Esc 关闭
- 命令双击：无参直接填发布栏；带参弹参数对话框（string/number/combo），确定后 `{param}` 替换后填充
- 命令管理弹窗：编辑/删除/上移/下移/收藏切换
- 发现菜单项：py_agent 蓝 / rs_agent 绿徽标；点击 → 复制 topic 到剪贴板 + 填充发布栏主题
- `delete_file` 命令 payload 经防误删拦截：参数等于受保护目录本身（C:/PYAPP、D:/PYAPP、C:/、C:/Windows、C:/Windows/System32、C:/Program Files、C:/Program Files (x86)、C:/ProgramData、C:/Users，大小写/路径分隔符归一化）时弹确认

### 7.2 主题（v1 仅暗色，gpui-component Theme 默认深色变体）

日志区等关键色值对齐 mqtt_dash 暗色（bg #282a36 系）；高亮色主题无关（黄 #FFFF00 / 橙 #FF8C00）。

## 8. 数据与持久化（与 mqtt_dash 格式完全兼容）

| 文件 | 格式 | 说明 |
|---|---|---|
| `Config.ini` | rust-ini，UTF-8 BOM 兼容 | `[API] h2api/h3api` `[PATH] ftp_log_path/ftp_data_path` `[INFO] appid=rs_dash, eqpid` `[DATA]` |
| `db/commands.json` | JSON 数组 `[{name, topic, payload, params, favorite}]` | 缺省/空/损坏 → 回落 31 条内置；2 空格缩进保存 |
| `db/topic_history.json` | JSON 字符串数组 | 最新在前、去重、上限 20 |
| `db/subscribe_config.json` | `{"subscribe_all": bool, "subscribe_result": bool}` | 默认 false/true（对齐 mqtt_dash 运行值） |
| `log/` | 按天文件 | 自实现 appender，格式对齐 loguru 可读性 |

- `db/`、`log/` 目录相对 exe 工作目录，启动自动创建（等价 `dir_init`）
- MQTT 连接默认值内置：broker `10.89.65.196:1883`、keepalive 60、随机 client_id（`rs_dash` 前缀 + 随机段）、默认用户名/密码同现网（与 rs_agent 设计 §7.1 一致：`52190675` / `52190675.`）；不做持久化（对齐 mqtt_dash 行为）
- payload 历史仅内存 50 条（连续去重，草稿保留语义与 mqtt_dash 一致）
- MQTT 订阅 qos 固定 0、发布 qos 固定 0（v1 无 UI）

## 9. 依赖清单

| crate | 用途 |
|---|---|
| gpui-kit 0.12（component + assets） | UI 框架 + gpui-component 组件 + 默认资源 |
| rumqttc | MQTT 3.1.1 客户端（AsyncClient + EventLoop） |
| tokio（rt 单线程特性） | 仅 mqtt 线程内部 runtime |
| async-channel | mqtt 线程 ↔ UI 双向桥接 |
| serde / serde_json | db/*.json + 发现响应解析 |
| rust-ini | Config.ini 读写（BOM 兼容） |
| chrono | 时间戳/时长/日志日期 |
| log + 自实现 appender | 日志门面 + 控制台/log/ 按天文件 |
| windows-sys | CreateMutexW 单实例 |
| rand | client_id 随机段 |
| anyhow | 错误处理 |

## 10. 错误处理

- mqtt 线程 `catch_unwind` 兜底：panic → `ThreadDead` 事件，UI 显示未连接状态，允许重新发起连接（重启 mqtt 线程）
- inbound payload 非 UTF-8：容错解码（replacement char），不丢消息
- 发现响应 JSON 解析失败：静默忽略（不进树、不报错）
- 所有 MQTT/文件 IO 错误记录日志，UI 不崩溃；连接失败状态在状态栏指示灯体现
- 全局日志级别 INFO，`RS_DASH_DEBUG=1` 切 DEBUG

## 11. 测试策略

- **单元测试**（cargo test，纯逻辑模块不依赖 UI）：`discovery.rs` 响应解析（py/rs 两种 topic 形态、厂别前缀实时发现、去重）、`commands.rs` 注册表/参数替换/防误删拦截、`echo_filter.rs` 2s 抑制、`store.rs` JSON 往返与上限、`config.rs` BOM/读写
- **手动集成**：本机 mosquitto 全链路（连接/订阅/发布/发现/cmd:hello 回环/断线重连）
- **UI 冒烟**（可选）：gpui_kit test harness 渲染关键面板

## 12. 里程碑

| 阶段 | 内容 |
|---|---|
| M0 | 环境：rustup(MSVC) + VS Build Tools（rsproxy 镜像）+ 项目骨架 + 首个 gpui 窗口跑通 |
| M1 | 骨架：主窗口三分区布局 + 暗色主题 + 菜单栏 + 静态状态栏 |
| M2 | MQTT：线程桥接 + 连接对话框 + 连接/断开/自动重连 + 状态栏动态刷新 |
| M3 | 发布栏 + 消息日志（过滤/搜索高亮/JSON 格式化/封顶/echo 抑制）+ 订阅管理 + 自动订阅 `{topic}/result` |
| M4 | 命令面板：31 内置 + 自定义 + 参数对话框 + commands.json + 收藏菜单 |
| M5 | 主题发现：探测 + 三级菜单 + 去重 + 双 appid 徽标 |
| M6 | 收尾：单实例、窗口图标、release 构建（strip/静态 CRT） |

## 13. v2 范围（本设计暂缓项）

- 亮/暗主题切换（gpui-component Theme 切换 + 持久化）
- 消息导出 JSON/CSV（UTF-8 BOM）
- FTP 软件 ID 菜单（supaftp，`/pypi/log/{厂别}` 列目录，小时级后台刷新）
- 截图按钮（`screenshot uploaded:` URL 拼接跳转）
- 主题搜索对话框（Ctrl+Shift+F，发现树扁平过滤）
- 查看日志菜单（打开 log/ 目录）、全屏显示、QoS 选择 UI
