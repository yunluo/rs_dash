# rs_dash ↔ mqtt_dash 100% 逐项比对报告

- 日期：2026-12-04
- 原版：`D:\Python_Work\mqtt_dash`（PyQt5 + paho-mqtt，v20261020）
- 新版：`D:\Python_Work\rs_dash`（Rust + gpui-kit + rumqttc，`feature/v1` @ `34bfb80`）
- 方法：两路全量源码盘点（逐文件通读），每条结论给 `file:line` 证据；差异再人工复核

## 0. 结论摘要

| 状态 | 含义 | 数量（约） |
|---|---|---|
| ✅ 一致 | 行为/文案/格式等价 | 60+ |
| ≈ 等价或更优 | 实现不同但达成同一目标，或修掉了原版缺陷 | 20 |
| ⚠️ 偏差 | 行为或文案与原版不同（用户可感知） | 45 |
| ❌ 缺失（未声明） | 原版有、新版无，且不在 v2 延后清单里 | 22 |
| ⏸ v2 已声明延后 | 设计文档 v2 清单内 | 8 |

**总体判断**：核心链路（连接/订阅/发布/日志/命令/发现/状态栏/持久化）功能齐备且可用；差异集中在
①文案与控件形态、②错误提示与计数重置等"周边行为"、③原版若干"环境耦合"功能（FTP/自更新/快捷方式/后台任务）未移植。

---

## A. 窗口与菜单

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| A1 | 窗口标题 | `MQTT智能化客户端`（`Config.app_title`，`myevent.py:70`） | 未设置（`titlebar: None`，全仓无 `set_window_title`，`APP_TITLE` 未引用） | ❌ | 需补 `window.set_window_title` |
| A2 | 默认尺寸 | 1200×800（`main_window.py:52`） | 1200×800 居中（`main.rs:166-175`） | ✅ | |
| A3 | 窗口图标 | `db/logo.ico`（`main_window.py:56-58`） | 无 | ❌ | 设计 M6 提到但未实现 |
| A4 | 全局字体 | Microsoft YaHei 10（`main_window.py:60`） | `Microsoft YaHei`（`app.rs:23-25`） | ✅ | |
| A5 | 启动主题 | 暗色（`main_window.py:65`） | 暗色（`main.rs:210-214`） | ✅ | |
| A6 | 菜单「程式」 | 关于软件 / 分隔 / 退出软件（`main_window.py:73-76`） | 同（`app.rs:70-78`） | ✅ | |
| A7 | 菜单「连接」 | MQTT连接 / 断开连接 / **分隔** / 订阅管理（`main_window.py:78-82`） | MQTT连接 / 断开连接 / 订阅管理（**无分隔**，`app.rs:84-120`） | ⚠️ | 外观 |
| A8 | 菜单「工具」 | 主题发现 / 搜索主题 / 导出数据 / 查看日志 / 分隔 / 切换主题 / 全屏显示（`main_window.py:84-94`） | 仅 主题发现（`app.rs:126-133`） | ⏸+❌ | 搜索主题⏸、导出⏸、查看日志⏸、切换主题⏸、全屏⏸（均在设计 v2 清单） |
| A9 | 退出行为 | `on_exit`：断开 MQTT + 日志 + quit（`myevent.py:466-473`） | `cx.quit()`（`app.rs:76-78`）；进程退出时 worker 通道关闭 → `try_disconnect` | ≈ | |
| A10 | 关闭按钮（X） | 无 `closeEvent`（不主动断开） | 同（无 close 处理） | ✅ | |
| A11 | 全局快捷键 | 仅 `Ctrl+Shift+F`=搜索主题（`main_window.py:87`） | 仅 `Ctrl+F`=聚焦日志搜索（`main.rs:56`） | ⚠️ | 见 K1/K2 |

## B. 状态栏

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| B1 | 连接指示 | 文本 `● 已连接` / `○ 未连接` + 主题色（`main_window.py:478-496`） | 仅彩色圆点（绿/黄/红，`status_bar.rs:23-29,68`） | ⚠️ | 缺状态文字；多出"连接中"黄点 |
| B2 | 服务器/客户端标签 | 仅连接后显示 `host:port`、`客户端: {id}`，断开清空（`main_window.py:489-490`） | 连接中即显示，断开/菜单断开后**仍保留**（`app.rs:102-110`、`status_bar.rs:36-45`） | ⚠️ | 断开后应清空 |
| B3 | 软件ID 按钮（FTP） | `软件ID` / `软件ID(n)` + 厂别子菜单 + 点击复制（`main_window.py:152-155,200-248`） | 无 | ⏸ | v2 |
| B4 | 截图按钮 | `截图`，tooltip=URL，点击打开（`main_window.py:177-182`；URL 解析 `myevent.py:206-223`） | 无 | ⏸ | v2 |
| B5 | 主题按钮文案 | `主题` / `主题(n)`（`main_window.py:255-266`） | 同（`status_bar.rs:74-78`） | ✅ | |
| B6 | 主题菜单结构 | 搜索主题… + 分隔 + 厂别→群组→设备（`main_window.py:268-322`） | 厂别→群组→设备（无"搜索主题…"，`status_bar.rs:79-190`） | ⏸+✅ | 三级结构一致 |
| B7 | 空树文案 | `（无数据）`（`main_window.py:283-285`） | `（无数据）`（`status_bar.rs:101-105`） | ✅ | |
| B8 | 群组显示名 | 去 `厂别/` 与 `py_agent/` 前缀（`main_window.py:292-299`） | 同（`status_bar.rs:117-125`） | ✅ | |
| B9 | >100 条简化 | 阈值 100，去 `群组_` 前缀（`main_window.py:37,300-319`） | 同（`status_bar.rs:11,127-141`） | ✅ | |
| B10 | 排序 | 厂别/群组/显示名均排序（`main_window.py:286-291`） | BTreeMap + `sort_by`（`status_bar.rs:145`） | ✅ | |
| B11 | 设备项文案 | 纯显示名 + tooltip=完整主题（`main_window.py:320-322`） | `[py] 名称` / `[rs] 名称`，无 tooltip（`status_bar.rs:155-161`） | ≈+⚠️ | 徽标为设计新增；tooltip 缺 |
| B12 | 点击设备 | 复制主题 + 填发布栏主题（`main_window.py:330-333`） | 同（`status_bar.rs:162-176` + `publish_bar.rs:58-62`） | ✅ | |
| B13 | 菜单重建时机 | 300ms 防抖 + 展开时重建（`myevent.py:257-265`） | 展开时同步重建（`status_bar.rs:82`） | ≈ | |
| B14 | 常用按钮文案 | `常用(n)`（`main_window.py:347`） | `常用(n)`（`status_bar.rs:194`） | ✅ | |
| B15 | 常用空态文案 | `（未设置常用命令）`（`main_window.py:348-352`） | `（无收藏）`（`status_bar.rs:206-209`） | ⚠️ | 文案 |
| B16 | 常用项 tooltip | `payload[:200]`（`main_window.py:362-367`） | 无 | ⚠️ | |
| B17 | 常用项点击 | → `on_command_click(idx)`（`myevent.py:665-667`） | → `activate_command(...)`（`status_bar.rs:213-222`） | ✅ | |
| B18 | 右侧计数文案 | `时长: --`、`速率: 0.0/s`、`订阅: 0`、`消息: 0`、`发送: 0`、`v{ver}`（`main_window.py:185-197,498-518`） | `时长 00:00:00`、`速率 0/s`、`订阅 0`、`消息 0`、`发送 0`、`v{ver}`（`status_bar.rs:230-235`） | ⚠️ | 缺冒号；未连接时长应为 `--` |
| B19 | 速率算法 | `len/5.0`，`{:.1f}`（`myevent.py:390-392`） | `len/5` 整数（`state.rs:189-192`） | ⚠️ | 精度低于原版 |
| B20 | 统计刷新周期 | 60s QTimer（`myevent.py:109-112`） | 1s 定时器（`main.rs:145-161`） | ≈ | 更快 |
| B21 | 断开时重置 | 清 `msg/sent` 计数、时长、速率、发现树（`mymqtt.py:88-94`、`myevent.py:143-165`） | 仅清发现树 + `started_at`（`main.rs:118-122`、`app.rs:102-110`） | ⚠️ | 计数未重置 |
| B22 | 清空日志时重置 | `set_stats(0,0)`（`myevent.py:541-548`） | 不重置（`message_log.rs:426-441`） | ⚠️ | |

## C. 命令面板

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| C1 | 标题/按钮 | `快捷命令` / `+ 添加` / `⚙ 管理`（`command_panel.py:320,326-332`） | 同（`command_panel.rs:67,147-178`） | ✅ | |
| C2 | 收藏不出现在列表 | 是（`command_panel.py:339-356`） | 是（`command_panel.rs:36-42`） | ✅ | |
| C3 | 空态 | `暂无命令`（`command_panel.py:343-348`） | `暂无命令`（`command_panel.rs:132-139`） | ✅ | |
| C4 | 名称回退 | `命令{idx+1}`（`command_panel.py:352`） | 无回退 | ⚠️ | 轻微 |
| C5 | 单击选中 / 双击激活 | QListWidget 选中 + `itemDoubleClicked`（`command_panel.py:322-324,358-361`） | 行高亮 + `click_count()>=2`（`command_panel.rs:81-107`） | ✅ | |
| C6 | 激活后聚焦 | `_focus_payload_edit()`：聚焦 payload、光标到末尾（`myevent.py:628-649,670-676`） | 仅填草稿，不移动焦点 | ⚠️ | |
| C7 | 内置 31 条名称 | `sysinfo - 系统信息` … `agent_config - 操作配置`（`command_panel.py:87-275`） | `系统信息` … `agent_config - 操作配置`（`commands.rs:49-83`） | ⚠️ | 命名体系不同 |
| C8 | 内置 payload | 固定示例值（`cmd:ping\|8.8.8.8\|4` 等），`params: []` | `{param}` 模板 + 参数定义（`cmd:ping\|{host}\|{count}`） | ⚠️ | **重大**：新版 20/31 条需弹参数框，原版全部直接填充 |
| C9 | 内置 topic | 全部 `cmd/request` | 全部 `""`（用发布栏当前主题） | ⚠️ | 原版无需先选设备即可下发 |
| C10 | 参数标记 | 无 | 行内 `⚙`（`command_panel.rs:118-124`） | ≈ | 新增 |
| C11 | 添加/编辑对话框字段 | 名称 + 消息内容 + 常用勾选（`dialogs.py:282-321`） | 名称 + 主题 + 消息内容 + 参数定义 + 常用勾选（`dialogs.rs:599-709`） | ⚠️ | 新版更强但字段不同 |
| C12 | 参数自动提取 | 从 payload `{name}` 自动提取并保留原类型（`dialogs.py:256-279`） | 需手写「名称:类型[:选项]」文本（`commands.rs:137-182`） | ⚠️ | 计划已记（④） |
| C13 | 参数对话框控件 | number=QSpinBox(-999999..999999)、combo=可编辑下拉、string=输入框（`dialogs.py:508-526`） | 全部文本输入（number 校验 f64，combo 仅默认首项、无下拉）（`dialogs.rs:454-596`） | ⚠️ | |
| C14 | 参数校验反馈 | QSpinBox 天然合法（无提示） | 非法/空值静默不关窗（`dialogs.rs:544-563`） | ⚠️ | 无提示 |
| C15 | 管理对话框标题/标签 | `管理快捷命令` / `所有快捷命令:`（`dialogs.py:369,375`） | 同（`dialogs.rs:859,864`） | ✅ | |
| C16 | 管理交互模型 | 选中行 + 底部 `编辑/删除/上移/下移/关闭` + 行内常用复选框 + tooltip（`dialogs.py:378-471`） | 每行 5 按钮（编辑/↑/↓/收藏/删除）+ ★ + 虚拟滚动列表（`dialogs.rs:712-873`） | ⚠️ | 功能等价、交互不同；无 tooltip |
| C17 | 删除确认 | 无（`myevent.py:736-744`） | 无（`dialogs.rs:836-848`） | ✅ | |
| C18 | 上移/下移越界 | 按钮禁用（`dialogs.py:468-471`） | no-op（`state.rs:117-124`） | ✅ | |
| C19 | 保存提示 | 校验提示框 `提示/请输入命令名称`、`请输入消息内容`；成功 `成功/命令已保存`（`myevent.py:679-694`） | 静默 return（`dialogs.rs:691-693`） | ⚠️ | 无任何反馈 |
| C20 | commands.json 外层字段 | `{name,topic,payload,params,favorite?}`（`command_panel.py:278-296`） | 同（`commands.rs:19-29`） | ✅ | |
| C21 | commands.json params 内部结构 | `{name,label,type,options?}` | `{name,kind}`（`kind` = string/number/combo{options}） | ⚠️ | **兼容风险**：原版文件在新版解析失败 → 回落内置 31 条并**丢弃用户命令**（`commands.rs:204-215`） |
| C22 | 空数组回落 | 非空数组才采用，否则回落内置（`command_panel.py:283-285`） | `[]` 解析成功 → 面板空 | ⚠️ | |
| C23 | delete_file 黑名单 | 9 项（`command_panel.py:35-47`） | 9 项一致（`commands.rs:96-104`） | ✅ | |
| C24 | delete_file 归一化 | `os.path.normpath`（折叠 `..`）（`command_panel.py:50-52`） | 折叠 `//` 与 `.`，**不折叠 `..`**（`commands.rs:100-117`） | ⚠️ | `C:/Windows/..` 原版拦截、新版放行 |
| C25 | delete_file 拦截位置 | 仅发布前（`myevent.py:572-581`） | 参数框「插入」+ 发布前（`dialogs.rs:565-578`、`publish_bar.rs:95-111`） | ≈ | 新版更严 |

## D. 发布栏

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| D1 | 布局 | `主题:` 标签 + 可编辑 combo（宽≥500、≤20 项）+ `发布`/`取消`（≤80px）+ payload（≤60px）（`publish_bar.py:145-176`） | `主题` 标签 + Input（可清空）+ `▼` 历史按钮 + `发布`/`取消` + `↑/↓` + Textarea(h56)（`publish_bar.rs:194-308`） | ⚠️ | 控件形态不同 |
| D2 | 主题历史 | 20 条、最新在前、去重、每次发布落盘（`publish_bar.py:28-50,180-192`） | 同（`store.rs:5-32`、`publish_bar.rs:126-132`） | ✅ | |
| D3 | 主题下拉过滤 | `_filter_text` 永为空=**死代码**（`publish_bar.py:139,215-223`） | 打开时按当前输入过滤（`publish_bar.rs:214-227`） | ≈ | 新版补齐了原版未完成的功能 |
| D4 | payload 历史 | 50 条、仅内存、连续去重（`publish_bar.py:63-82`） | 同（`state.rs:194-205`） | ✅ | |
| D5 | payload 历史浏览 | 键盘 ↑/↓（`publish_bar.py:84-101`） | 仅 `↑`/`↓` 按钮（`publish_bar.rs:150-186,284-299`） | ⚠️ | 计划已记（②） |
| D6 | payload 占位符 | `消息内容 (Enter 发布, Shift+Enter 换行)`（`publish_bar.py:174`） | `消息内容（Enter 发布 / Shift+Enter 换行）`（`publish_bar.rs:39`） | ⚠️ | 文案 |
| D7 | Enter / Shift+Enter | 发布 / 换行（`publish_bar.py:92-99`） | 同（`publish_bar.rs:38,70-76`） | ✅ | |
| D8 | 取消 | 清 payload，不清主题（`publish_bar.py:163-166,239-241`） | 同（`publish_bar.rs:263-273`） | ✅ | |
| D9 | QoS | 固定 0、无 UI（`publish_bar.py:230-233`） | 固定 0、无 UI（`mqtt_worker.rs:108`） | ✅ | |
| D10 | 发布前校验 | 空主题/空 payload 弹提示框（`myevent.py:564-570`） | 空主题静默 return；空 payload 仍发布（`publish_bar.rs:89-93`） | ⚠️ | |
| D11 | 未连接发布 | 弹 `错误/发布失败，请检查连接状态`，不计数不写日志（`myevent.py:602-603`、`mymqtt.py:192-215`） | UI 仍计数 + 写 `→` 日志 + 落盘主题历史，仅 worker 丢弃（`mqtt_worker.rs:100-105`、`publish_bar.rs:115-141`） | ⚠️ | **重要** |
| D12 | 发布后不清空 payload | 是（`myevent.py:560` vs `:585-601`） | 是（`publish_bar.rs:88-148`） | ✅ | |
| D13 | 回声抑制 | deque(maxlen=20) + 2s TTL + 精确 topic+payload（`myevent.py:41-42,176-179`） | VecDeque（无条数上限）+ 2s TTL + 精确匹配（`echo_filter.rs:4,21-42`） | ≈ | |
| D14 | 自动订阅 `{topic}/result` | 受 `subscribe_result` 控制（`myevent.py:589-593`） | 同（`publish_bar.rs:133-141`） | ✅ | |
| D15 | 手动 `cmd:hello` 解除自动 hello 过滤 | 有（`myevent.py:596-601`） | 无（新版从不抑制自动 hello 响应） | ⚠️ | 见 H7 |

## E. 消息日志

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| E1 | 区块标题 | `消息日志:`（`message_log.py:82`） | 无 | ⚠️ | 轻微 |
| E2 | 方向按钮文案 | `所有信息` / `已接收` / `已发送`（`message_log.py:84-101`） | `所有消息` / `已接收` / `已发送`（`message_log.rs:304-306`） | ⚠️ | `所有信息`≠`所有消息` |
| E3 | 自动滚动 / JSON / 清空 | `自动滚动`、`JSON格式化`、`清空日志`（`message_log.py:103-119`） | `自动滚动`、`JSON 格式化`、`清空日志`（`message_log.rs:370-441`） | ✅/⚠️ | JSON 文案多空格 |
| E4 | 字号控件 | `字体大小:` + QSpinBox 8–24、默认 10、步长 1（`message_log.py:123-128,430-433`） | `A-`/`A+` + 数字，8–24、默认 12、步长 2（`message_log.rs:69,403-425`） | ⚠️ | 默认字号与步长不同 |
| E5 | 搜索栏可见性 | 默认隐藏，Ctrl+F 显示/隐藏并清空（`message_log.py:173,320-331`） | 常驻显示（`message_log.rs:307-312`） | ⚠️ | |
| E6 | 搜索框占位符 | `搜索 Payload...`（`message_log.py:147-153`） | `筛选 Payload…`（`message_log.rs:38-42`） | ⚠️ | 文案 |
| E7 | 模式切换 | `筛选` 复选按钮（勾选=筛选）（`message_log.py:139-145`） | 按钮文案在 `筛选`/`高亮` 间切换（`message_log.rs:313-329`） | ⚠️ | 交互不同 |
| E8 | 筛选计数文案 | `筛选: {n} 条`（`message_log.py:401-405`） | 同（`message_log.rs:248-255`） | ✅ | |
| E9 | 高亮计数文案 | `0 个匹配` / `{i}/{n} 个匹配` / `{n} 个匹配`（n=消息数、i=出现序号，口径混用）（`message_log.py:414-419`） | `{cur}/{total} 个匹配`（total=出现次数，口径一致）（`message_log.rs:248-255`） | ≈ | 新版修正原版口径 bug；0 匹配时文案不同 |
| E10 | 高亮颜色 | 黄 `#FFFF00` / 橙 `#FF8C00`，前景 `#000000`（`message_log.py:58-64`） | 黄/橙同，前景 `#1F2328`（`message_log.rs:287-288,480-484`） | ⚠️ | 前景色略异 |
| E11 | 高亮大小写 | **大小写敏感**（与计数不一致，原版缺陷）（`message_log.py:372-378`） | 大小写不敏感（`message_log.rs:100-118`） | ≈ | 新版更好 |
| E12 | ▲/▼ 可见性 | 常显，筛选模式禁用（`message_log.py:159-171,387-393`） | 仅高亮模式显示（`message_log.rs:330-368`） | ⚠️ | 轻微 |
| E13 | 行文本格式 | `[ts] {→\|←} {topic}\n{payload}\n{─×50}`（`message_log.py:201`） | 完全一致（`message_log.rs:145-160`） | ✅ | |
| E14 | 时间格式 | `%Y-%m-%d %H:%M:%S`（`message_log.py:200`） | 同（`state.rs:157`） | ✅ | |
| E15 | JSON 格式化时机 | 仅对新增消息生效，切换不回溯（原版缺陷）（`message_log.py:192-197,435-436`） | 实时重排全部（`message_log.rs:454-458`） | ≈ | 新版更好 |
| E16 | 封顶 | 5000 + 前裁剪（`message_log.py:36,205-212`） | 5000 + 前裁剪（`state.rs:8,173-175`） | ✅ | |
| E17 | 清空行为 | 清日志 + 清搜索 + **重置计数**（`message_log.py:221-232`、`myevent.py:541-548`） | 清日志 + 清搜索，计数不重置（`message_log.rs:426-441`） | ⚠️ | |
| E18 | 日志底色 | 暗色 `#282a36`（`message_log.py:55-56,422-425`） | 主题默认底（`message_log.rs:290`） | ⚠️ | 外观 |
| E19 | 底部计数 | 无 | `共 N 条` / `显示 M 条`（`message_log.rs:513-522`） | ≈ | 新增 |
| E20 | **缺陷** | — | JSON 格式化 + 高亮模式时"当前匹配"错位（`starts/counts` 用原始 payload，高亮区间用格式化文本）（`message_log.rs:231` vs `:469`） | ❌ | 需修 |

## F. 连接对话框

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| F1 | 标题 | `MQTT 连接设置`（`dialogs.py:99`） | `MQTT 连接`（`dialogs.rs:91`） | ⚠️ | 文案 |
| F2 | 引导文案 | `请设置 MQTT Broker 连接参数:`、`认证信息（可选）:`（`dialogs.py:106,130`） | 无 | ⚠️ | 轻微 |
| F3 | 字段标签 | `服务器地址:`/`端口:`/`心跳(s):`/`客户端ID:`/`用户名`/`密码`（`dialogs.py:110-137`） | `服务器`/`端口`/`心跳(秒)`/`客户端 ID`/`用户名`/`密码`（`dialogs.rs:96-101`） | ⚠️ | 文案 |
| F4 | 默认值 | `10.89.65.196` / 1883 / 60 / `52190675` / `52190675.`（`dialogs.py:110-137`） | 同（`dialogs.rs:17-21`） | ✅ | |
| F5 | 客户端 ID | `mqtt_dash_<6 位小写字母数字>`（`dialogs.py:31-34`） | `rs_dash_<12 hex>`（`bridge.rs:80-88`） | ⚠️ | 设计要求；broker ACL 需确认 |
| F6 | 端口/心跳范围 | spin 1–65535 / 10–300（`dialogs.py:113-122`） | 文本 + `unwrap_or` 默认（`dialogs.rs:120-132`）；keepalive 下限 10（`mqtt_worker.rs:71`） | ⚠️ | 无范围校验 |
| F7 | 按钮 | 仅 `连接`（`dialogs.py:139-143`） | `取消` + `连接`（`dialogs.rs:103-152`） | ≈ | |
| F8 | 再次打开预填 | 每次回到默认值（`dialogs.py:97-137`） | 复用 `last_conn`（`dialogs.rs:42-62`） | ≈ | 新版更好 |
| F9 | 连接失败提示 | `MQTT错误/连接失败，请检查服务器地址和端口`、`无法发起连接请求`（`myevent.py:140,518-520`） | 无弹窗，仅日志 + 红点（`mqtt_worker.rs:220-232`） | ⚠️ | |
| F10 | 断开提示 | `MQTT/已断开连接`、`当前未连接`（`myevent.py:528-538`） | 无 | ⚠️ | |
| F11 | 重连策略 | 5s 固定循环 + paho 自动重连（`mymqtt.py:152-178`） | rumqttc 内置重连 + poll 错误 2s 重试（`mqtt_worker.rs:9,220-234`） | ≈ | 间隔不同 |
| F12 | 重连后重放订阅 | 是（`mymqtt.py:79-81`） | 是（`mqtt_worker.rs:172-183`） | ✅ | |
| F13 | clean session | paho 默认（v3.1.1 → true） | 显式 true（`mqtt_worker.rs:75`） | ✅ | |
| F14 | 凭证设置条件 | username 非空即设（`mymqtt.py:145-146`） | 需 username **与** password 都存在（`mqtt_worker.rs:72-74`） | ⚠️ | 仅用户名场景不发凭证 |
| F15 | payload 解码 | utf-8 `errors="replace"`（`mymqtt.py:96-103`） | `String::from_utf8_lossy`（`mqtt_worker.rs:210-218`） | ✅ | |

## G. 订阅对话框

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| G1 | 标题 | `订阅管理`（`subscribe_dialog.py:101`） | `订阅管理`（`dialogs.rs:228`） | ✅ | |
| G2 | 预设区文案 | `预设订阅选项:`、`订阅全局 #（接收所有 MQTT 消息）`、`自动订阅 /result（发送消息时自动订阅 {主题}/result）`（`subscribe_dialog.py:114-123`） | `启动时自动订阅 #`、`发布后自动订阅 {topic}/result`（`dialogs.rs:331-371`） | ⚠️ | 文案 |
| G3 | 手动订阅区 | `手动订阅主题:` + 占位 `输入要订阅的主题（支持 + 和 # 通配符）` + `订阅`（`subscribe_dialog.py:127-134`） | 占位 `主题（支持 # 和 + 通配）` + `订阅`（`dialogs.rs:173-177,239-266`） | ⚠️ | 文案 |
| G4 | 已订阅区 | `当前已订阅主题:` + 列表 + `取消订阅`/`全部取消`（`subscribe_dialog.py:138-163`） | 列表 + 行内 `取消订阅`（`dialogs.rs:196-223,309-314`） | ⚠️ | **缺 `全部取消`** |
| G5 | 应用/关闭 | `应用`（持久化+生效）+ `关闭`（`subscribe_dialog.py:144-163,232-251`） | 仅 `关闭`；勾选即时生效并落盘（`dialogs.rs:316-322,334-371`） | ⚠️ | 无「应用」语义 |
| G6 | 订阅 # 入口 | 勾选框 + 应用（无独立按钮） | 勾选框 + **额外** `订阅 #（全部）` 按钮（`dialogs.rs:267-288`） | ≈ | |
| G7 | 空态 | `（暂无订阅）`（`subscribe_dialog.py:196-214`） | `（暂无订阅）`（`dialogs.rs:217-223`） | ✅ | |
| G8 | 通配符 | 支持 `+`/`#`，不做校验（`subscribe_dialog.py:130`） | 同（`dialogs.rs:247-264`） | ✅ | |
| G9 | 配置键 | `subscribe_all`、`subscribe_result`（`subscribe_dialog.py:37-48`） | 同（`store.rs:34-44`） | ✅ | |
| G10 | 配置默认值 | `{false,false}`（示例文件 `{false,true}`）（`subscribe_dialog.py:37-48`） | `{false,true}`（`store.rs:40-44`） | ⚠️ | |
| G11 | 启动恢复 `#` | **不恢复**（仅勾选状态）（`subscribe_dialog.py:115-118`） | 恢复 `#` 订阅（`main.rs:85-94`） | ≈ | 新版更好，行为不同 |
| G12 | 手动订阅列表持久化 | 不持久化 | 不持久化 | ✅ | |
| G13 | **缺陷** | — | 行内取消 `#` 后 `subscribe_all` 仍为 true → 下次启动重新订阅（`dialogs.rs:205-212` vs `:341-353`） | ❌ | 需修 |

## H. 主题发现

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| H1 | 厂别列表 | 5 个硬编码（`myevent.py:49`） | 5 个硬编码（`discovery.rs:5`）；设计称"Config.ini 可覆盖"未实现 | ⚠️ | |
| H2 | 探测消息 | `{f}/py_agent` + `cmd:hello`（`myevent.py:247-250`） | `{f}/py_agent` + `{f}/rs_agent`（`discovery.rs:33-43`） | ≈ | 设计要求双兼容 |
| H3 | 自动订阅 | `{f}/py_agent/result`（`myevent.py:226-230`） | + `{f}/rs_agent/+/+/result`（`discovery.rs:46-56`） | ≈ | |
| H4 | 结果解析 | 仅 py 形态；`filename == "cmd:hello"` 大小写敏感（`myevent.py:281-303`） | py 2 段 + rs 4 段；filename 大小写不敏感（`discovery.rs:80-107`） | ≈ | 新版更宽 |
| H5 | 被动发现 | ≥2 段、非 `/result`、厂别前缀即加入（`myevent.py:334-367`） | 恰好 4 段且 app ∈ {py_agent,rs_agent}（`discovery.rs:117-133`） | ⚠️ | 新版更窄 |
| H6 | 去重 / 断开清空 | 按完整主题去重；断开清空（`myevent.py:319-322,162-164`） | 同（`discovery.rs:169-178`、`main.rs:116,121`） | ✅ | |
| H7 | 自动 hello 响应抑制 | 抑制（不计数、不写日志），手动 `cmd:hello` 后解除（`myevent.py:182-184,596-601`） | 不抑制（发现响应会进日志并计数）（`main.rs:124-129`） | ⚠️ | **重要**：新版日志更吵 |
| H8 | 工具→主题发现 | 清空树 + 重新探测（`myevent.py:233-254`） | 仅重发探测，不清树（`mqtt_worker.rs:134-146`） | ⚠️ | 旧设备不会消失 |
| H9 | 徽标颜色 | 无徽标 | 文本 `[py]`/`[rs]`（设计要求蓝/绿彩色）（`status_bar.rs:155`） | ⚠️ | 设计未完全落地 |

## I. 持久化与配置

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| I1 | `Config.ini` 读取 | `[API] h2api/h3api`、`[PATH] ftp_log_path/ftp_data_path`、`[INFO] appid/eqpid`、`[DATA] x`（`utils.py:973-1056`） | 读 INFO/PATH/API；`[DATA]` 仅在回写时保留（`config.rs:28-70`） | ≈ | |
| I2 | `Config.ini` 回写 | 仅在规范化 eqpid/ftp_log_path 时原子写（`utils.py:1033-1053`） | 仅在 eqpid 有大写时回写（`config.rs:45-56`） | ≈ | |
| I3 | `ftp_*`/`h2api`/`h3api` 用途 | FTP 日志上传、自更新、API 检测（`utils.py:3948-4034,1300-1428`） | 解析后**从未使用**（`config.rs:57-68`） | ❌ | 相关功能整体未移植 |
| I4 | `db/commands.json` | 见 C20–C22 | | ⚠️ | |
| I5 | `db/topic_history.json` | 字符串数组、最新在前、20 条（`publish_bar.py:28-50`） | 同（`store.rs:5-32`） | ✅ | |
| I6 | `db/subscribe_config.json` | 键一致（`subscribe_dialog.py:34-68`） | 键一致（`store.rs:34-67`） | ✅ | |
| I7 | 日志文件 | `log/{YYYYMMDD}.log`，loguru DEBUG、00:00 轮转、90 天保留（`utils.py:1496-1512`） | 同路径，自研 logger、默认 INFO（`RS_DASH_DEBUG=1`→DEBUG）、无轮转/保留（`logger.rs:16-49`） | ⚠️ | |
| I8 | 窗口图标 `db/logo.ico` | 读（`main_window.py:56-58`） | 无 | ❌ | |
| I9 | `重啟.vbs` | 启动时生成（`utils.py:4423-4515`） | 无 | ❌ | |
| I10 | `db/user.dat` 退出清理 | 有（`utils.py:1637-1657`） | 无 | ❌ | |
| I11 | 导出文件（JSON/CSV） | `ExportDialog` + `export_messages`（`dialogs.py:162-210`、`mymqtt.py:256-273`） | 无 | ⏸ | v2 |
| I12 | FTP 日志上传 / 自更新 / 桌面快捷方式 / 后台任务（rpa_alive、check_api_list_fhq、agent_install_patch） | 有（`utils.py:7730-7762,4518-4567,1362-1428`） | 无 | ❌ | 未在 v2 清单 |
| I13 | 未持久化项 | 主题、窗口几何、连接参数、日志内容、发现树、计数 | 同（`last_conn` 仅内存） | ✅ | |

## J. MQTT 细节

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| J1 | 线程模型 | paho 线程 + Qt 信号（`mymqtt.py:289-310`） | std 线程 + current-thread tokio + async-channel（`mqtt_worker.rs:35-54`） | ≈ | 架构等价 |
| J2 | 请求非阻塞 | paho 同步调用 | `try_*` + 通道容量 256（`mqtt_worker.rs:10,108-197`） | ≈ | 新版自锁防护 |
| J3 | 未连接发布 | 拒绝并返回 False（`mymqtt.py:192-215`） | worker 丢弃 + warn（`mqtt_worker.rs:100-105`） | ≈ | UI 侧差异见 D11 |
| J4 | 订阅集合跨连接 | `_topics` 保留（`mymqtt.py:79-81`） | `shared.subs` 保留（`mqtt_worker.rs:24-30`） | ✅ | |
| J5 | 消息历史（导出用） | 1000 条 OrderedDict（`mymqtt.py:44,106-118`） | 无（导出 v2） | ⏸ | |
| J6 | 速率窗口 | 5s（`myevent.py:40,191-195`） | 5s（`state.rs:10,178-192`） | ✅ | 显示精度见 B19 |
| J7 | `ThreadDead` | 无此概念 | 视为终态、需重启应用（设计要求可重启线程）（`main.rs:131-134`） | ⚠️ | 已记录 |
| J8 | 手动断开后可重连 | 是 | 是（worker 保活）（`mqtt_worker.rs:89-99,150-158`） | ✅ | |

## K. 快捷键 / 主题 / 全屏

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| K1 | Ctrl+F | 仅日志聚焦时；显示/隐藏搜索栏并清空（`message_log.py:320-331`） | 全局；仅聚焦搜索框（`main.rs:56-70`） | ⚠️ | 触发范围与行为不同 |
| K2 | Ctrl+Shift+F | 搜索主题对话框（`main_window.py:87`） | 无 | ⏸ | v2 |
| K3 | payload ↑/↓ | 有（`publish_bar.py:86-91`） | 无（仅按钮） | ⚠️ | |
| K4 | 搜索框 Enter/Shift+Enter 导航 | 有（`message_log.py:339-345`） | 无（`message_log.rs`） | ⚠️ | 设计 §7.1 提到 |
| K5 | Esc | 隐藏搜索栏并清空 / 主题框清过滤（`message_log.py:335-338`、`publish_bar.py:214-219`） | 三处输入 `clean_on_escape`（`message_log.rs:41`、`publish_bar.rs:33`、`dialogs.rs:176`） | ≈ | |
| K6 | 主题切换（明/暗） | 有 + 主题 QSS（`main_window.py:378-474`） | 无（仅暗色） | ⏸ | v2 |
| K7 | 全屏 | 有（`myevent.py:489-494`） | 无 | ⏸ | v2 |
| K8 | 配色体系 | 自定义 QSS（暗 `#282a36`/`#44475a`/`#bd93f9`…） | gpui-kit 主题色 | ⚠️ | 外观不同 |

## L. 日志 / 单实例 / 启动 / 提示

| # | 项目 | 原版 | 新版 | 状态 | 说明 |
|---|---|---|---|---|---|
| L1 | 单实例 | 命名互斥（基于 PYSTAND 路径）+ 弹窗 `软件报警/该软件已启动,请勿重复启动`（`utils.py:1241-1297`） | 命名互斥（基于 exe 路径 hash）+ stderr `rs_dash 已在运行`（`single_instance.rs:7-22`、`main.rs:29-32`） | ⚠️ | 无弹窗、文案不同 |
| L2 | 启动不自动连接 | 是 | 是 | ✅ | |
| L3 | 错误/提示弹窗 | 14+ 种 QMessageBox（`myevent.py:140,519,536,538,565,569,576,603,613,617,620,685,688,694`） | 仅 `禁止删除` 告警（`publish_bar.rs:103-107`、`dialogs.rs:570-576`） | ⚠️ | 大量缺失 |
| L4 | 桌面快捷方式 | 启动时创建（`utils.py:4518-4567`） | 无 | ❌ | |
| L5 | 关于对话框 | 10 行，含 `基于 PyQt5 + paho-mqtt 开发`、主题切换说明（`dialogs.py:218-248`） | 12 行，技术栈改 Rust、去掉主题切换说明（`dialogs.rs:375-419`） | ⚠️ | 合理改写 |

---

## M. 新版自身缺陷（建议必修）

| # | 缺陷 | 位置 | 影响 |
|---|---|---|---|
| M1 | JSON 格式化 + 高亮模式下"当前匹配"错位（计数用原始 payload，高亮用格式化文本） | `message_log.rs:231` vs `:469` | 高亮导航跳错 |
| M2 | `commands_signature` 未包含 param 类型/选项 → 仅改参数类型不刷新列表 | `commands.rs:185-201` | 面板/管理列表显示过期 |
| M3 | 行内取消 `#` 后 `subscribe_all` 仍为 true → 重启又自动订阅 | `dialogs.rs:205-212` vs `:341-353` | 订阅状态与配置不一致 |
| M4 | 未连接发布仍计数 + 写日志 + 落盘主题历史 | `publish_bar.rs:115-141` + `mqtt_worker.rs:100-105` | 统计/日志失真 |
| M5 | 断开连接后状态栏仍显示 host:port / 客户端 ID | `app.rs:102-110` | 状态误导 |
| M6 | 断开 / 清空日志不重置计数（原版会重置） | `main.rs:118-122`、`message_log.rs:426-441` | 统计与原版不一致 |
| M7 | `commands.json` 为空数组时面板空白（原版回落内置） | `commands.rs:204-215` | 极端配置下无命令 |
| M8 | 原版 `commands.json`（params 结构不同）在新版解析失败 → **丢弃用户命令** | `commands.rs:204-215` | 迁移风险 |
| M9 | 自动 hello 响应未被抑制（原版抑制） | `main.rs:124-129` | 日志噪音、计数偏差 |
| M10 | 工具→主题发现不清空旧树 | `mqtt_worker.rs:134-146` | 僵尸设备残留 |
| M11 | 速率整数显示（原版一位小数） | `state.rs:189-192` | 精度低 |
| M12 | 窗口标题未设置 | `main.rs:166-175` | 任务栏/标题空白 |
| M13 | `..` 路径不折叠 → 防误删比原版宽松 | `commands.rs:100-117` | `C:/Windows/..` 可被下发 |
| M14 | 仅填用户名时不带凭证 | `mqtt_worker.rs:72-74` | 认证场景差异 |
| M15 | 面板双击后不聚焦 payload | `command_panel.rs:89-107` | 需手动点回输入框 |
| M16 | 参数对话框 combo 无下拉、number 非数字框 | `dialogs.rs:454-596` | 与原版控件不符 |

## N. 未声明的缺失（不在 v2 清单）

A1 窗口标题、A3 窗口图标、C4 名称回退、C6 激活后聚焦、C19 保存提示、D5 payload ↑↓ 键盘、
D10 发布校验提示、D11 未连接发布语义、E1 区块标题、E5 搜索栏显隐、F2 引导文案、F6 范围校验、
F9/F10 连接/断开提示、G4 全部取消、G5 应用按钮、H1 厂别可配置、H8 重发清树、
I3 FTP/API 配置未使用、I8 图标、I9 重启脚本、I10 user.dat 清理、I12 FTP 上传/自更新/快捷方式/后台任务、
L1 单实例弹窗、L4 桌面快捷方式。

## O. v2 已声明延后（设计文档 `:49, :270-277`）

主题切换（含持久化）、消息导出 JSON/CSV、FTP 软件 ID 菜单、截图按钮、主题搜索对话框（Ctrl+Shift+F）、
查看日志菜单、全屏显示、QoS 选择 UI。

## P. 建议修复优先级

- **P0（行为失真/数据风险）**：M4、M8、M1、M3、M9、M13
- **P1（与原版可感知差异）**：M5、M6、M10、M11、M12、A7/B18 文案、E2/E5/E6/D6/F1/F3/G2/G3 文案、C7–C9 命令体系、K1、K3、K4、L3 关键提示（空主题/空 payload/连接失败/发布失败）
- **P2（补齐未声明缺失）**：C19、F9/F10、G4/G5、C6、M15、M16、I8/I9/I10/L4
- **保持 v2**：O 全部 8 项
