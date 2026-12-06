//! 消息日志视图。
//!
//! 原 gpui 版用的是「变高虚拟列表」：一条消息是一个整块（时间/方向/主题 + payload +
//! 分隔线），payload 可占多行。cpui 的 `ui.list` 行高固定，因此这里把每条消息
//! 按显示宽度折行后拆成若干「行」，用行缓存 + 固定行高列表还原同样的观感：
//!
//!   * 每行携带样式分段（时间/主题灰、方向色、命中高亮、分隔线淡）
//!   * 行缓存按消息 id 增量维护：新消息追加、超过上限被裁剪时同步裁剪
//!   * 查询词/过滤/字号/折行宽度变化时整体重建
//!
//! 交互照搬原版：方向过滤、搜索（筛选=隐藏不匹配 / 高亮=全部显示并标出命中）、
//! 命中计数与 ▲▼ 导航、自动跟随、JSON 格式化、字号增减、清空日志、
//! Home/End/PgUp/PgDn 滚动。

use crate::state::{AppState, ConnState, MsgEntry};
use cpui::{Color, Font, FontSystem, Response, Ui};
use std::collections::{HashMap, VecDeque};

/// 方向过滤
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DirFilter {
    All,
    Received,
    Sent,
}

/// 一行内的样式分段
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SegStyle {
    /// 时间、主题（次要文字）
    Muted,
    /// 方向箭头（发=主色，收=成功色）
    Dir(bool),
    /// 正文
    Normal,
    /// 搜索命中
    Match,
    /// 分隔线（更淡）
    Dim,
}

/// 一个显示行：文本 + 样式分段（字节区间，相对本行）
#[derive(Clone, Debug)]
pub struct LogLine {
    text: String,
    segs: Vec<(usize, usize, SegStyle)>,
}

/// 行缓存：与 `state.entries` 按 id 对齐
struct LogCache {
    /// 已缓存的消息 id
    ids: VecDeque<u64>,
    /// 每条消息占用的行数
    counts: VecDeque<usize>,
    /// 每条消息的命中次数
    hits: VecDeque<usize>,
    /// 全部显示行
    lines: VecDeque<LogLine>,
}

impl LogCache {
    fn new() -> Self {
        Self {
            ids: VecDeque::new(),
            counts: VecDeque::new(),
            hits: VecDeque::new(),
            lines: VecDeque::new(),
        }
    }

    fn clear(&mut self) {
        self.ids.clear();
        self.counts.clear();
        self.hits.clear();
        self.lines.clear();
    }
}

/// 重建缓存所需的参数（任一变化即整体重建）
#[derive(PartialEq)]
struct CacheKey {
    query: String,
    dir: DirFilter,
    filter_mode: bool,
    font_size: f32,
    json_fmt: bool,
    wrap_width: f32,
}

pub struct MessageLogView {
    pub dir: DirFilter,
    /// true = 隐藏不匹配的行；false = 全部显示，命中处高亮
    pub filter_mode: bool,
    pub query: String,
    pub font_size: f32,
    pub json_fmt: bool,
    pub autoscroll: bool,
    /// 命中导航游标
    pub nav_index: usize,
    cache: LogCache,
    cache_key: Option<CacheKey>,
    /// 单字符宽度缓存（等宽字体下 ASCII 宽度相同）
    widths: HashMap<char, f32>,
}

impl Default for MessageLogView {
    fn default() -> Self {
        Self {
            dir: DirFilter::All,
            filter_mode: true,
            query: String::new(),
            font_size: 12.0,
            json_fmt: true,
            autoscroll: true,
            nav_index: 0,
            cache: LogCache::new(),
            cache_key: None,
            widths: HashMap::new(),
        }
    }
}

impl MessageLogView {
    pub fn new() -> Self {
        Self::default()
    }

    /// 命中总数（当前可见集合内）
    fn total_hits(&self) -> usize {
        self.cache.hits.iter().sum()
    }

    /// 可见消息条数
    fn visible_count(&self) -> usize {
        self.cache.ids.len()
    }
}

/// 分隔线宽度（与 py 版 `"─" * 50` 一致）
const SEPARATOR_WIDTH: usize = 50;

/// 与 py 版一致的整块文本：
/// ```text
/// [2026-12-04 12:00:00] → smoke/log
/// payload...
/// ──────────────────────────────────────────────────
/// ```
/// 返回 (整块文本, payload 在整块中的起始字节偏移)。
fn format_block(time: &str, arrow: &str, topic: &str, payload: &str) -> (String, usize) {
    let header = format!("[{time}] {arrow} {topic}");
    let offset = header.len() + 1; // 头部行 + '\n'
    let block = format!("{header}\n{payload}\n{}", "─".repeat(SEPARATOR_WIDTH));
    (block, offset)
}

/// 大小写不敏感查找，返回 (start, end) 字节区间（保证落在 UTF-8 边界）。
/// 大小写折叠改变字节长度时退化为大小写敏感查找，避免越界。
fn find_ranges(text: &str, q: &str) -> Vec<(usize, usize)> {
    if q.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let ql = q.to_lowercase();
    if lower.len() != text.len() {
        return text
            .match_indices(q)
            .map(|(i, m)| (i, i + m.len()))
            .collect();
    }
    lower
        .match_indices(&ql)
        .map(|(i, m)| (i, i + m.len()))
        .collect()
}

fn pretty_json(payload: &str) -> String {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| payload.to_string())
}

/// 单字符宽度（按字符缓存）。
fn char_width(fs: &FontSystem, font: Font, ch: char, widths: &mut HashMap<char, f32>) -> f32 {
    if let Some(w) = widths.get(&ch) {
        return *w;
    }
    let w = fs.measure(font, &ch.to_string()).max(1.0);
    widths.insert(ch, w);
    w
}

/// 一段文本的宽度。
fn text_width(
    fs: &FontSystem,
    font: Font,
    s: &str,
    widths: &mut HashMap<char, f32>,
) -> f32 {
    s.chars()
        .map(|ch| char_width(fs, font, ch, widths))
        .sum()
}

/// 按宽度折行，返回每行在原文中的字节区间（相对 `base` 的绝对偏移）。
/// 拉丁文优先在空格处断行，CJK 逐字断行。
fn wrap_ranges(
    fs: &FontSystem,
    font: Font,
    s: &str,
    base: usize,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < s.len() {
        if text_width(fs, font, &s[start..], widths) <= max_w {
            out.push((base + start, base + s.len()));
            break;
        }
        // 逐字累加，找到能放下的位置
        let mut w = 0.0f32;
        let mut last_ok = start;
        let mut cut: Option<usize> = None;
        for (i, ch) in s[start..].char_indices() {
            let cw = char_width(fs, font, ch, widths);
            if w + cw > max_w {
                break;
            }
            w += cw;
            last_ok = start + i + ch.len_utf8();
            if ch == ' ' {
                cut = Some(last_ok);
            }
        }
        if last_ok == start {
            // 单个字符就超宽：强制断一个字符，避免死循环
            let ch_len = s[start..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            last_ok = start + ch_len;
        }
        // 断点：靠后的空格优先（太靠前则逐字断）
        let brk = match cut {
            Some(c) if c > start + (last_ok - start) / 2 => c,
            _ => last_ok,
        };
        out.push((base + start, base + brk));
        // 跳过断行处的空格
        let mut ns = brk;
        while ns < s.len() && s.as_bytes()[ns] == b' ' {
            ns += 1;
        }
        start = if ns > start { ns } else { brk.max(start + 1) };
    }
    if out.is_empty() {
        out.push((base, base + s.len()));
    }
    out
}

/// 把整块文本拆成显示行（先按 '\n' 分物理行，再按宽度折行）。
fn build_lines(
    block: &str,
    spans: &[(usize, usize, SegStyle)],
    fs: &FontSystem,
    font: Font,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> Vec<LogLine> {
    let mut lines = Vec::new();
    for (idx, phys) in block.split('\n').enumerate() {
        let base = phys_start(block, idx);
        for (a, b) in wrap_ranges(fs, font, phys, base, max_w, widths) {
            let text = block[a..b].to_string();
            let segs = spans
                .iter()
                .filter_map(|(s, e, st)| {
                    let sa = (*s).max(a);
                    let eb = (*e).min(b);
                    if sa >= eb {
                        None
                    } else {
                        Some((sa - a, eb - a, *st))
                    }
                })
                .collect();
            lines.push(LogLine { text, segs });
        }
    }
    lines
}

/// 第 idx 个物理行（按 '\n' 分隔）在整块中的起始字节偏移。
fn phys_start(block: &str, idx: usize) -> usize {
    if idx == 0 {
        return 0;
    }
    let mut off = 0usize;
    for (i, line) in block.split('\n').enumerate() {
        if i == idx {
            return off;
        }
        off += line.len() + 1;
    }
    off
}

/// 一条消息的样式分段（时间/箭头/主题灰，payload 正文 + 命中高亮，分隔线淡）。
fn message_spans(e: &MsgEntry, payload_text: &str, payload_offset: usize, query: &str) -> Vec<(usize, usize, SegStyle)> {
    let arrow = if e.sent { "→" } else { "←" };
    let time_end = e.time.len() + 2; // "[time]" 全 ASCII
    let arrow_start = time_end + 1;
    let arrow_end = arrow_start + arrow.len();
    let sep_start = payload_offset + payload_text.len() + 1; // payload 后的 '\n'
    let mut spans: Vec<(usize, usize, SegStyle)> = vec![
        (0, time_end, SegStyle::Muted),
        (arrow_start, arrow_end, SegStyle::Dir(e.sent)),
        (
            arrow_end + 1,
            payload_offset.saturating_sub(1),
            SegStyle::Muted,
        ),
    ];
    // payload：正文 + 命中高亮（高亮区间落在 payload 内）
    let payload_end = payload_offset + payload_text.len();
    let ranges = if query.is_empty() {
        Vec::new()
    } else {
        find_ranges(payload_text, query)
    };
    // last 是 payload 段内的游标（相对块首就是 payload_offset）
    let mut last = payload_offset;
    for (a, b) in ranges {
        let a = payload_offset + a;
        let b = payload_offset + b;
        if a > last {
            spans.push((last, a, SegStyle::Normal));
        }
        spans.push((a, b, SegStyle::Match));
        last = b;
    }
    if last < payload_end {
        spans.push((last, payload_end, SegStyle::Normal));
    }
    spans.push((sep_start, block_len(e, payload_text), SegStyle::Dim));
    spans
}

/// 分隔线的字节长度（"─" 是 3 字节，不能用字符数当字节数）。
fn separator_bytes() -> usize {
    "─".repeat(SEPARATOR_WIDTH).len()
}

/// 整块文本长度（与 format_block 一致）。
fn block_len(e: &MsgEntry, payload_text: &str) -> usize {
    let arrow = if e.sent { "→" } else { "←" };
    let header = format!("[{}] {} {}", e.time, arrow, e.topic);
    header.len() + 1 + payload_text.len() + 1 + separator_bytes()
}

/// 消息是否通过当前过滤条件。
fn passes(dir: DirFilter, filter_mode: bool, query: &str, e: &MsgEntry) -> bool {
    match dir {
        DirFilter::All => true,
        DirFilter::Received => !e.sent,
        DirFilter::Sent => e.sent,
    }
    .then_some(())
    .filter(|_| {
        if filter_mode && !query.is_empty() {
            e.payload.to_lowercase().contains(&query) || e.topic.to_lowercase().contains(&query)
        } else {
            true
        }
    })
    .is_some()
}

/// 把一条消息转成显示行。
fn message_lines(
    e: &MsgEntry,
    query: &str,
    json_fmt: bool,
    fs: &FontSystem,
    font: Font,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> (Vec<LogLine>, usize) {
    let payload_text = if json_fmt {
        pretty_json(&e.payload)
    } else {
        e.payload.clone()
    };
    let (block, payload_offset) = format_block(&e.time, arrow_of(e), &e.topic, &payload_text);
    let spans = message_spans(e, &payload_text, payload_offset, query);
    let hits = find_ranges(&payload_text, query).len();
    let lines = build_lines(&block, &spans, fs, font, max_w, widths);
    (lines, hits)
}

fn arrow_of(e: &MsgEntry) -> &'static str {
    if e.sent {
        "→"
    } else {
        "←"
    }
}

/// 同步行缓存：追加新消息、裁剪被丢弃的旧消息；参数变化时整体重建。
fn sync_cache(
    view: &mut MessageLogView,
    state: &AppState,
    key: CacheKey,
    fs: &FontSystem,
    font: Font,
) {
    if view.cache_key.as_ref() != Some(&key) {
        rebuild_cache(view, state, key, fs, font);
        return;
    }
    let ids: Vec<u64> = state.entries.iter().map(|e| e.id).collect();
    // 头部裁剪：state 丢弃了最旧的消息
    if let Some(&first) = ids.first() {
        while let Some(&cid) = view.cache.ids.front() {
            if cid < first {
                let n = view.cache.counts.pop_front().unwrap_or(0);
                view.cache.hits.pop_front();
                view.cache.ids.pop_front();
                for _ in 0..n {
                    view.cache.lines.pop_front();
                }
            } else {
                break;
            }
        }
    } else {
        view.cache.clear();
    }
    // 尾部追加
    let cache_last = view.cache.ids.back().copied();
    let start = match cache_last {
        None => 0,
        Some(cl) => ids.iter().position(|&id| id > cl).unwrap_or(ids.len()),
    };
    if start < ids.len() {
        // 缓存比 state 还新（state 被清空重填）→ 整体重建
        if let Some(cl) = cache_last {
            if cl > ids[ids.len() - 1] {
                rebuild_cache(view, state, key, fs, font);
                return;
            }
        }
        for (i, &id) in ids.iter().enumerate().skip(start) {
            let e = &state.entries[i];
            if !passes(view.dir, view.filter_mode, &view.query, e) {
                view.cache.ids.push_back(id);
                view.cache.counts.push_back(0);
                view.cache.hits.push_back(0);
                continue;
            }
            let (lines, hits) = message_lines(
                e,
                &view.query,
                view.json_fmt,
                fs,
                font,
                key.wrap_width,
                &mut view.widths,
            );
            let n = lines.len();
            view.cache.ids.push_back(id);
            view.cache.counts.push_back(n);
            view.cache.hits.push_back(hits);
            for l in lines {
                view.cache.lines.push_back(l);
            }
        }
    }
}

/// 整体重建行缓存。
fn rebuild_cache(
    view: &mut MessageLogView,
    state: &AppState,
    key: CacheKey,
    fs: &FontSystem,
    font: Font,
) {
    view.cache.clear();
    view.widths.clear();
    for e in &state.entries {
        if !passes(view.dir, view.filter_mode, &view.query, e) {
            view.cache.ids.push_back(e.id);
            view.cache.counts.push_back(0);
            view.cache.hits.push_back(0);
            continue;
        }
        let (lines, hits) = message_lines(
            e,
            &view.query,
            view.json_fmt,
            fs,
            font,
            key.wrap_width,
            &mut view.widths,
        );
        let n = lines.len();
        view.cache.ids.push_back(e.id);
        view.cache.counts.push_back(n);
        view.cache.hits.push_back(hits);
        for l in lines {
            view.cache.lines.push_back(l);
        }
    }
    view.cache_key = Some(key);
}

/// 渲染一行（按样式分段上色）。
fn render_line(ui: &mut Ui<'_>, line: &LogLine, t: &cpui::Theme, hl_bg: Color, hl_fg: Color) {
    let sent_color = t.accent;
    let recv_color = t.success;
    ui.rich_text::<()>(|rt| {
        let mut pos = 0usize;
        for (a, b, style) in &line.segs {
            if *a > pos {
                rt.text(&line.text[pos..*a]).mono();
            }
            let run = rt.text(&line.text[*a..*b]).mono();
            match style {
                SegStyle::Muted => {
                    run.muted();
                }
                SegStyle::Dir(sent) => {
                    run.text_color(if *sent { sent_color } else { recv_color });
                }
                SegStyle::Normal => {}
                SegStyle::Match => {
                    run.bg(hl_bg).text_color(hl_fg);
                }
                SegStyle::Dim => {
                    run.text_color(t.border);
                }
            }
            pos = *b;
        }
        if pos < line.text.len() {
            rt.text(&line.text[pos..]).mono();
        }
    });
}

/// 日志视图（工具栏 + 列表 + 底部计数）。
pub fn render(view: &mut MessageLogView, state: &mut AppState, ui: &mut Ui<'_>) {
    let t = ui.theme();
    let surface = t.surface;
    let muted = t.muted_foreground;
    let hl_bg = t.selection;
    let hl_fg = t.foreground;

    // 空态：不是空白，而是下一步的指引
    let empty_hint = if state.entries.is_empty() {
        Some(match state.conn {
            ConnState::Disconnected => {
                "未连接 Broker —— 菜单「连接 → MQTT 连接」后，收发的消息会显示在这里"
            }
            _ => "等待消息…（已自动发送主题发现探测）",
        })
    } else {
        None
    };

    // 右侧栏可用宽度：工具栏按它封顶，避免把窗口右侧顶出去
    let avail = ui.available_width();
    ui.column().w_fill().h_fill().children(|ui| {
        render_toolbar(view, state, avail, ui);
        ui.container(cpui::Style::row().w_fill().h_fill().bg(surface))
        .children(|ui| {
            if let Some(hint) = empty_hint {
                ui.column().w_fill().h_fill().center().children(|ui| {
                    ui.text(hint).text_color(muted);
                });
            } else {
                render_list(view, state, ui, hl_bg, hl_fg);
            }
        });
        // 底部计数
        ui.row()
            .w_fill()
            .px(8.0)
            .py(4.0)
            .justify_between()
            .text_size(11.0)
            .text_color(muted)
            .children(|ui| {
                ui.text(format_args!("共 {} 条", state.entries.len()));
                ui.text(format_args!("显示 {} 条", view.visible_count()));
            });
    });
}

/// 工具栏：方向过滤、搜索、筛选/高亮、命中计数、自动滚动、JSON 格式化、字号、清空。
fn render_toolbar(
    view: &mut MessageLogView,
    state: &mut AppState,
    avail: f32,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    let muted = t.muted_foreground;
    let mut query = view.query.clone();

    ui
        .row()
        .w_fill()
        // 宽度上限：否则工具栏的内容宽度会把右侧栏撑宽，窗口右边的按钮被顶出去
        .max_w(avail)
        .px(8.0)
        .py(4.0)
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .bg(t.muted)
        .children(|ui| {
            for (label, d) in [
                ("所有消息", DirFilter::All),
                ("已接收", DirFilter::Received),
                ("已发送", DirFilter::Sent),
            ] {
                let b = ui.button(label).small();
                let b = if view.dir == d { b.primary() } else { b.ghost() };
                if b.clicked() {
                    view.dir = d;
                    view.nav_index = 0;
                }
            }
            let input = ui
                .text_input(&mut query)
                .small()
                .w(190.0)
                .icon(cpui::IconName::Search)
                .placeholder("筛选 Payload…")
                .response();
            if input.changed() {
                view.query = query.trim().to_string();
                view.nav_index = 0;
            }
            // Ctrl+F：显式把焦点给搜索框（autofocus 只在控件首次出现时生效，
            // 用过一次之后再按 Ctrl+F 就没反应了）
            if ui.action(crate::Action::FocusSearch) {
                ui.focus(&input);
            }
            let b = ui.button("筛选").small();
            let b = if view.filter_mode { b.primary() } else { b.ghost() };
            if b.clicked() {
                view.filter_mode = true;
                view.nav_index = 0;
            }
            let b = ui.button("高亮").small();
            let b = if !view.filter_mode { b.primary() } else { b.ghost() };
            if b.clicked() {
                view.filter_mode = false;
                view.nav_index = 0;
            }
            // 命中计数 + ▲▼ 导航（仅高亮模式）
            let total_hits = view.total_hits();
            if !view.filter_mode && !view.query.is_empty() && total_hits > 0 {
                let cur = view.nav_index % total_hits;
                ui.text(format_args!("{}/{} 个匹配", cur + 1, total_hits))
                    .text_sm()
                    .text_color(muted);
                if ui.button("▲").ghost().small().clicked() {
                    view.nav_index = view.nav_index.saturating_sub(1);
                }
                if ui.button("▼").ghost().small().clicked() {
                    view.nav_index = view.nav_index.saturating_add(1);
                }
            } else if view.filter_mode && !view.query.is_empty() {
                ui.text(format_args!("筛选: {} 条", view.visible_count()))
                    .text_sm()
                    .text_color(muted);
            }
            ui.spacer();
            ui.checkbox(&mut view.autoscroll, "自动滚动");
            ui.checkbox(&mut view.json_fmt, "JSON 格式化");
            if ui.button("A-").ghost().small().clicked() {
                view.font_size = (view.font_size - 2.0).max(8.0);
            }
            ui.text(format_args!("{:.0}", view.font_size)).text_sm();
            if ui.button("A+").ghost().small().clicked() {
                view.font_size = (view.font_size + 2.0).min(24.0);
            }
            if ui.button("清空日志").ghost().small().clicked() {
                state.entries.clear();
                view.cache.clear();
                view.cache_key = None;
                view.nav_index = 0;
            }
        });
}

/// 日志列表（固定行高的虚拟列表）。
fn render_list(
    view: &mut MessageLogView,
    state: &AppState,
    ui: &mut Ui<'_>,
    hl_bg: Color,
    hl_fg: Color,
) {
    let t = ui.theme();
    // 折行宽度：列表可用宽度减去左右留白（available_width 需要可变借用，先算）
    let wrap_width = (ui.available_width() - 16.0).max(120.0);
    let fs = ui.font_system();
    let font = Font::mono(view.font_size);
    let key = CacheKey {
        query: view.query.clone(),
        dir: view.dir,
        filter_mode: view.filter_mode,
        font_size: view.font_size,
        json_fmt: view.json_fmt,
        wrap_width,
    };
    sync_cache(view, state, key, fs, font);

    let line_count = view.cache.lines.len();
    let row_h = (view.font_size * 1.45).max(14.0);
    let lines: Vec<LogLine> = view.cache.lines.iter().cloned().collect();
    let mut list = ui
        .list(line_count)
        .row_height(row_h)
        .fill();
    if view.autoscroll {
        list = list.stick_to_end();
    }
    let resp: Response = list.show(|ui, row| {
        if let Some(line) = lines.get(row) {
            // 左侧留白 8px（原版日志行的 px_2）
            ui.row().w_fill().px(8.0).children(|ui| {
                render_line(ui, line, &t, hl_bg, hl_fg);
            });
        }
    });

    // 键盘滚动：Home/End/PgUp/PgDn（输入框聚焦时按键被输入框优先消费）
    let page = (resp.rect().h / row_h).max(1.0);
    if ui.action(crate::Action::ScrollLogHome) {
        ui.set_scroll_offset(&resp, 0.0);
    }
    if ui.action(crate::Action::ScrollLogEnd) {
        ui.scroll_to_end(&resp);
    }
    if ui.action(crate::Action::ScrollLogPageUp) {
        let off = ui.scroll_offset(&resp);
        ui.set_scroll_offset(&resp, (off - page * row_h).max(0.0));
    }
    if ui.action(crate::Action::ScrollLogPageDown) {
        let off = ui.scroll_offset(&resp);
        ui.set_scroll_offset(&resp, off + page * row_h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, sent: bool, payload: &str) -> MsgEntry {
        MsgEntry {
            id,
            time: "2026-12-04 12:00:00".to_string(),
            topic: "smoke/log".to_string(),
            payload: payload.to_string(),
            sent,
        }
    }

    #[test]
    fn find_ranges_case_insensitive() {
        assert_eq!(
            find_ranges("Hello hello HELLO", "hello"),
            vec![(0, 5), (6, 11), (12, 17)]
        );
        assert!(find_ranges("abc", "").is_empty());
        assert!(find_ranges("abc", "zzz").is_empty());
    }

    #[test]
    fn find_ranges_cjk() {
        let text = "响应结果:成功";
        let r = find_ranges(text, "成功");
        assert_eq!(r.len(), 1);
        assert_eq!(&text[r[0].0..r[0].1], "成功");
    }

    #[test]
    fn format_block_matches_py_layout() {
        let (block, offset) = format_block("2026-12-04 12:00:00", "→", "smoke/log", "hi");
        assert_eq!(block, "[2026-12-04 12:00:00] → smoke/log\nhi\n".to_string() + &"─".repeat(50));
        assert_eq!(&block[offset..offset + 2], "hi");
    }

    #[test]
    fn passes_filters_by_direction_and_query() {
        let recv = entry(1, false, "hello world");
        let sent = entry(2, true, "bye");
        assert!(passes(DirFilter::All, true, "", &recv));
        assert!(passes(DirFilter::Received, true, "", &recv));
        assert!(!passes(DirFilter::Sent, true, "", &recv));
        assert!(passes(DirFilter::Sent, true, "", &sent));
        // 筛选模式：查询命中 payload 或 topic
        assert!(passes(DirFilter::All, true, "hello", &recv));
        assert!(!passes(DirFilter::All, true, "nope", &recv));
        // 高亮模式：不过滤
        assert!(passes(DirFilter::All, false, "nope", &recv));
    }

    /// 整块消息拆成的行：头部行、payload 行、分隔线行，各行文本不得重复。
    #[test]
    fn message_block_splits_into_header_payload_and_separator() {
        use cpui::{Font, FontSet, FontSystem};
        let fs = FontSystem::new(&FontSet::default()).expect("字体系统");
        let font = Font::mono(12.0);
        let e = entry(1, false, "{\"temp\":22.0}");
        let payload_text = e.payload.clone();
        let (block, payload_offset) = format_block(&e.time, "←", &e.topic, &payload_text);
        let spans = message_spans(&e, &payload_text, payload_offset, "");
        let mut widths = std::collections::HashMap::new();
        let lines = build_lines(&block, &spans, &fs, font, 600.0, &mut widths);
        assert_eq!(lines.len(), 3, "头部 + payload + 分隔线");
        assert_eq!(lines[0].text, "[2026-12-04 12:00:00] ← smoke/log");
        assert_eq!(lines[1].text, "{\"temp\":22.0}");
        assert_eq!(lines[2].text, "─".repeat(SEPARATOR_WIDTH));
        // 头部行只带三段样式（时间/方向/主题），不能把 payload 的样式算进来
        assert_eq!(lines[0].segs.len(), 3);
        assert_eq!(lines[0].segs[0].2, SegStyle::Muted);
        assert_eq!(lines[0].segs[1].2, SegStyle::Dir(false));
        assert_eq!(lines[0].segs[2].2, SegStyle::Muted);
        // 分段必须单调递增且不重叠（否则渲染会重复文字）
        for line in &lines {
            let mut last = 0usize;
            for (a, b, _) in &line.segs {
                assert!(*a >= last, "分段必须有序且不重叠: {line:?}");
                assert!(a <= b);
                last = *b;
            }
        }
    }

    #[test]
    fn spans_cover_header_and_payload() {
        let e = entry(1, true, "abc");
        let (block, offset) = format_block(&e.time, "→", &e.topic, &e.payload);
        let spans = message_spans(&e, &e.payload, offset, "b");
        // 时间段
        assert_eq!(spans[0].0, 0);
        assert_eq!(spans[0].2, SegStyle::Muted);
        // 方向段
        assert!(spans.iter().any(|s| s.2 == SegStyle::Dir(true)));
        // 命中段
        assert!(spans.iter().any(|s| s.2 == SegStyle::Match));
        // 分隔线
        assert!(spans.iter().any(|s| s.2 == SegStyle::Dim));
        assert_eq!(block.len(), block_len(&e, &e.payload));
        // 分隔线段必须落在 UTF-8 边界上，且覆盖到块尾
        let dim = spans.iter().find(|s| s.2 == SegStyle::Dim).unwrap();
        assert_eq!(dim.1, block.len());
        assert!(block.is_char_boundary(dim.0) && block.is_char_boundary(dim.1));
    }
}