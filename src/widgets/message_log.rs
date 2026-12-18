//! 消息日志视图。
//!
//! 原 gpui 版用的是「变高虚拟列表」：一条消息是一个整块（时间/方向/主题 + payload +
//! 分隔线），payload 可占多行。cpui 的 `ui.list` 行高固定，因此这里把每条消息
//! 按显示宽度折行后拆成若干「行」，用行缓存 + 固定行高列表还原同样的观感：
//!
//!   * 每行携带样式分段（时间/主题灰、方向色、命中高亮、分隔线淡）
//!   * 行元数据按消息 id 增量维护（每条消息的行数/命中数）；新消息追加、
//!     被裁剪时同步裁剪；查询词/过滤/字号/折行宽度变化时整体重建
//!   * 折行后的行文本只为当前可见的少量消息生成并缓存（有界窗口），
//!     避免 5000 条消息的折行副本常驻内存
//!
//! 交互照搬原版：方向过滤、搜索（筛选=隐藏不匹配 / 高亮=全部显示并标出命中）、
//! 命中计数与 ▲▼ 导航、自动跟随、JSON 格式化、字号增减、清空日志、
//! Home/End/PgUp/PgDn 滚动。

use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState, DraftFill, MsgEntry};
use crate::widgets::publish_bar::{do_publish, PublishNotice};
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

/// 可见消息的渲染行窗口缓存：只为最近显示过的少量消息保留折行文本，
/// 避免把全部消息的折行 String 与样式分段常驻内存。
struct RenderedCache {
    by_id: HashMap<u64, Vec<LogLine>>,
    order: VecDeque<u64>,
    total_lines: usize,
}

/// 窗口缓存上限：同时保留最近显示过的消息数与总行数（先触发者淘汰最旧）
const RENDERED_MAX_MSGS: usize = 64;
const RENDERED_MAX_LINES: usize = 4096;

impl RenderedCache {
    fn new() -> Self {
        Self {
            by_id: HashMap::new(),
            order: VecDeque::new(),
            total_lines: 0,
        }
    }

    fn clear(&mut self) {
        self.by_id.clear();
        self.order.clear();
        self.total_lines = 0;
    }

    fn clear_and_shrink(&mut self) {
        self.clear();
        self.by_id.shrink_to_fit();
        self.order.shrink_to_fit();
    }

    fn get(&self, id: u64) -> Option<&Vec<LogLine>> {
        self.by_id.get(&id)
    }

    fn remove(&mut self, id: u64) {
        if let Some(lines) = self.by_id.remove(&id) {
            self.total_lines = self.total_lines.saturating_sub(lines.len());
            if let Some(pos) = self.order.iter().position(|x| *x == id) {
                self.order.remove(pos);
            }
        }
    }

    fn insert(&mut self, id: u64, lines: Vec<LogLine>) {
        if self.by_id.contains_key(&id) {
            self.remove(id);
        }
        self.total_lines += lines.len();
        self.order.push_back(id);
        self.by_id.insert(id, lines);
        while self.order.len() > RENDERED_MAX_MSGS
            || (self.total_lines > RENDERED_MAX_LINES && self.order.len() > 1)
        {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(old_lines) = self.by_id.remove(&old) {
                self.total_lines = self.total_lines.saturating_sub(old_lines.len());
            }
        }
    }
}

/// 行缓存：与 `state.entries` 一一对应，只保存每条消息的行数/命中数；
/// 行的实际文本仅在可见时按需生成（见 `RenderedCache`）。
struct LogCache {
    /// 已缓存的消息 id
    ids: VecDeque<u64>,
    /// 每条消息占用的行数
    counts: VecDeque<usize>,
    /// 每条消息的命中次数
    hits: VecDeque<usize>,
    /// 全部可见行总数（`counts` 之和）
    total_lines: usize,
    /// 可见消息的折行文本窗口缓存
    rendered: RenderedCache,
}

impl LogCache {
    fn new() -> Self {
        Self {
            ids: VecDeque::new(),
            counts: VecDeque::new(),
            hits: VecDeque::new(),
            total_lines: 0,
            rendered: RenderedCache::new(),
        }
    }

    fn clear(&mut self) {
        self.ids.clear();
        self.counts.clear();
        self.hits.clear();
        self.total_lines = 0;
        self.rendered.clear();
    }

    /// 清空并释放缓冲区容量（「清空日志」时调用，避免高水位容量长期占用）
    fn clear_and_shrink(&mut self) {
        self.clear();
        self.ids.shrink_to_fit();
        self.counts.shrink_to_fit();
        self.hits.shrink_to_fit();
        self.rendered.clear_and_shrink();
    }

    /// 显示行下标 → 所属消息 id（`counts` 里 0 行的消息自动跳过）
    fn entry_id_at_line(&self, line: usize) -> Option<u64> {
        let mut acc = 0usize;
        for (&id, &n) in self.ids.iter().zip(self.counts.iter()) {
            if line < acc + n {
                return Some(id);
            }
            acc += n;
        }
        None
    }

    /// 取显示行（不可见/超出范围返回 None）；缺缓存时生成该消息的折行文本。
    fn line_at(
        &mut self,
        row: usize,
        entries: &VecDeque<MsgEntry>,
        key: &CacheKey,
        fs: &FontSystem,
        font: Font,
        widths: &mut HashMap<char, f32>,
    ) -> Option<LogLine> {
        let mut acc = 0usize;
        for (idx, &n) in self.counts.iter().enumerate() {
            if row < acc + n {
                let e = entries.get(idx)?;
                let line_ix = row - acc;
                if self.rendered.get(e.id).is_none() {
                    let (lines, _) = message_lines(
                        e,
                        &key.query,
                        key.json_fmt,
                        fs,
                        font,
                        key.wrap_width,
                        widths,
                    );
                    self.rendered.insert(e.id, lines);
                }
                return self.rendered.get(e.id).and_then(|ls| ls.get(line_ix)).cloned();
            }
            acc += n;
        }
        None
    }
}

/// 重建缓存所需的参数（任一变化即整体重建）
#[derive(Clone, PartialEq)]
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
    /// 命中导航游标
    pub nav_index: usize,
    cache: LogCache,
    cache_key: Option<CacheKey>,
    /// 单字符宽度缓存（等宽字体下 ASCII 宽度相同）
    widths: HashMap<char, f32>,
    /// 右键菜单指向的消息快照（菜单打开期间保持不变）
    context_entry: Option<MsgEntry>,
    /// 右键「重发」被拦截时的提示（由 RootApp 转交 DialogsView 弹窗）
    pub pending_notice: Option<PublishNotice>,
}

impl Default for MessageLogView {
    fn default() -> Self {
        Self {
            dir: DirFilter::All,
            filter_mode: true,
            query: String::new(),
            font_size: 12.0,
            json_fmt: true,
            nav_index: 0,
            cache: LogCache::new(),
            cache_key: None,
            widths: HashMap::new(),
            context_entry: None,
            pending_notice: None,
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

    /// 可见消息条数（筛选模式下行数为 0 的消息不计入）
    fn visible_count(&self) -> usize {
        self.cache.counts.iter().filter(|&&n| n > 0).count()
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

/// 按宽度折行，返回每行在原文中的字节区间（相对 `base` 的绝对偏移）。
/// 拉丁文优先在空格处断行，CJK 逐字断行。
///
/// 单次扫描累加宽度（旧实现每行都对剩余整串重新测宽，长 payload 下是 O(n²)）。
fn wrap_ranges(
    fs: &FontSystem,
    font: Font,
    s: &str,
    base: usize,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if s.is_empty() {
        out.push((base, base));
        return out;
    }
    let mut start = 0usize;
    while start < s.len() {
        // 逐字累加，找到能放下的位置
        let mut w = 0.0f32;
        let mut last_ok = start;
        let mut cut: Option<usize> = None;
        let mut broke = false;
        for (i, ch) in s[start..].char_indices() {
            let cw = char_width(fs, font, ch, widths);
            if w + cw > max_w {
                broke = true;
                break;
            }
            w += cw;
            last_ok = start + i + ch.len_utf8();
            if ch == ' ' {
                cut = Some(last_ok);
            }
        }
        if !broke {
            // 剩余全部放得下
            out.push((base + start, base + s.len()));
            break;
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
            e.payload.to_lowercase().contains(query) || e.topic.to_lowercase().contains(query)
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
    let formatted = json_fmt.then(|| pretty_json(&e.payload));
    let payload_text = formatted.as_deref().unwrap_or(e.payload.as_str());
    let (block, payload_offset) = format_block(&e.time, arrow_of(e), &e.topic, payload_text);
    let spans = message_spans(e, payload_text, payload_offset, query);
    let hits = find_ranges(payload_text, query).len();
    let lines = build_lines(&block, &spans, fs, font, max_w, widths);
    (lines, hits)
}

/// 只统计一条消息折行后的总行数与命中数（不生成/保留行文本），
/// 供行元数据缓存使用；可见时再按需生成对应消息的 `LogLine`。
fn message_metrics(
    e: &MsgEntry,
    query: &str,
    json_fmt: bool,
    fs: &FontSystem,
    font: Font,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> (usize, usize) {
    let formatted = json_fmt.then(|| pretty_json(&e.payload));
    let payload_text = formatted.as_deref().unwrap_or(e.payload.as_str());
    let (block, _) = format_block(&e.time, arrow_of(e), &e.topic, payload_text);
    let hits = find_ranges(payload_text, query).len();
    let mut lines = 0usize;
    for phys in block.split('\n') {
        lines += wrap_ranges(fs, font, phys, 0, max_w, widths).len();
    }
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
    key: &CacheKey,
    fs: &FontSystem,
    font: Font,
) {
    if view.cache_key.as_ref() != Some(key) {
        rebuild_cache(view, state, key, fs, font);
        return;
    }
    // 缓存比 state 还新（state 被清空重填）→ 整体重建
    if let (Some(cl), Some(last)) = (view.cache.ids.back().copied(), state.entries.back()) {
        if cl > last.id {
            rebuild_cache(view, state, key, fs, font);
            return;
        }
    }
    let dir = view.dir;
    let filter_mode = view.filter_mode;
    let json_fmt = view.json_fmt;
    let query = view.query.clone();
    let cache = &mut view.cache;
    let widths = &mut view.widths;
    // 头部裁剪：state 丢弃了最旧的消息
    if let Some(first) = state.entries.front() {
        while let Some(&cid) = cache.ids.front() {
            if cid < first.id {
                let n = cache.counts.pop_front().unwrap_or(0);
                cache.hits.pop_front();
                cache.ids.pop_front();
                cache.total_lines = cache.total_lines.saturating_sub(n);
                cache.rendered.remove(cid);
            } else {
                break;
            }
        }
    } else {
        cache.clear();
        return;
    }
    // 尾部追加
    let cache_last = cache.ids.back().copied();
    let start = match cache_last {
        None => 0,
        Some(cl) => match state.entries.binary_search_by(|e| e.id.cmp(&cl)) {
            Ok(i) => i + 1,
            Err(i) => i,
        },
    };
    for e in state.entries.iter().skip(start) {
        if !passes(dir, filter_mode, query.as_str(), e) {
            cache.ids.push_back(e.id);
            cache.counts.push_back(0);
            cache.hits.push_back(0);
            continue;
        }
        let (n, hits) = message_metrics(
            e,
            query.as_str(),
            json_fmt,
            fs,
            font,
            key.wrap_width,
            widths,
        );
        cache.ids.push_back(e.id);
        cache.counts.push_back(n);
        cache.hits.push_back(hits);
        cache.total_lines += n;
    }
}

/// 整体重建行缓存。
fn rebuild_cache(
    view: &mut MessageLogView,
    state: &AppState,
    key: &CacheKey,
    fs: &FontSystem,
    font: Font,
) {
    let dir = view.dir;
    let filter_mode = view.filter_mode;
    let json_fmt = view.json_fmt;
    let query = view.query.clone();
    let cache = &mut view.cache;
    let widths = &mut view.widths;
    cache.clear();
    widths.clear();
    for e in &state.entries {
        if !passes(dir, filter_mode, query.as_str(), e) {
            cache.ids.push_back(e.id);
            cache.counts.push_back(0);
            cache.hits.push_back(0);
            continue;
        }
        let (n, hits) = message_metrics(
            e,
            query.as_str(),
            json_fmt,
            fs,
            font,
            key.wrap_width,
            widths,
        );
        cache.ids.push_back(e.id);
        cache.counts.push_back(n);
        cache.hits.push_back(hits);
        cache.total_lines += n;
    }
    view.cache_key = Some(key.clone());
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
pub fn render(
    view: &mut MessageLogView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    let surface = t.surface;
    let muted = t.muted_foreground;
    let hl_bg = t.selection;
    let hl_fg = t.foreground;

    // 空态：不是空白，而是下一步的指引
    let empty_hint = if state.entries.is_empty() {
        Some(match state.conn {
            ConnState::Disconnected => {
                "未连接 MQTT —— 菜单「连接 → MQTT 连接」后，收发的消息会显示在这里"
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
        // 工具栏与日志区的分界线（亮色主题下两者底色接近，靠这条线分层）
        ui.container(cpui::Style::row().w_fill().h(1.0).bg(t.border));
        ui.container(cpui::Style::row().w_fill().h_fill().bg(surface))
        .children(|ui| {
            if let Some(hint) = empty_hint {
                ui.column().w_fill().h_fill().center().children(|ui| {
                    ui.text(hint).text_color(muted);
                });
            } else {
                render_list(view, state, mqtt, ui, hl_bg, hl_fg);
            }
        });
        // 底部计数（合并为一条 12px 文本，原 11px 过小且分置两端）
        ui.row()
            .w_fill()
            .px(8.0)
            .py(4.0)
            .children(|ui| {
                ui.text(format_args!(
                    "共 {} 条 · 显示 {} 条",
                    state.entries.len(),
                    view.visible_count()
                ))
                .text_size(12.0)
                .text_color(muted);
            });
    });
}

/// 右侧栏宽度达到此值时工具栏单行排布（左侧「快捷命令」标题行按同一阈值对齐高度）。
const TOOLBAR_WIDE_AVAIL: f32 = 900.0;

/// 日志工具栏高度：宽屏单行 32px（24px 控件 + 上下各 4px），
/// 窄屏两行 60px（两行 24px + 4px 间距 + 上下各 4px）。
pub fn toolbar_height(avail: f32) -> f32 {
    if avail >= TOOLBAR_WIDE_AVAIL {
        32.0
    } else {
        60.0
    }
}

/// 工具栏：方向过滤、搜索、筛选/高亮、命中计数、JSON 格式化、字号、清空。
///
/// 宽窗口（默认 1200）单行排布；窄窗口显式拆成两行，而不是靠 flex_wrap 折行
/// 导致同类控件被拆散、第二行靠左、搜索框被挤扁。
fn render_toolbar(
    view: &mut MessageLogView,
    state: &mut AppState,
    avail: f32,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        // 宽度上限：否则工具栏的内容宽度会把右侧栏撑宽，窗口右边的按钮被顶出去
        .max_w(avail)
        .h(toolbar_height(avail))
        .px(8.0)
        .py(4.0)
        .gap(4.0)
        .items_center()
        // 用窗框底色（亮色主题 #EBECF0）而不是 near-white 的 muted，
        // 让工具栏与日志主体有清晰分界
        .bg(t.background)
        .children(|ui| {
            if avail >= TOOLBAR_WIDE_AVAIL {
                // 单行：过滤条件 + 显示选项 + 字号 + 清空
                toolbar_dir_group(view, ui);
                crate::widgets::vdivider(ui);
                // 搜索框吃满中间剩余宽度（去掉自动滚动开关后空间更充裕）
                toolbar_search_group(view, ui);
                crate::widgets::vdivider(ui);
                toolbar_display_group(view, ui);
                crate::widgets::vdivider(ui);
                toolbar_font_group(view, ui);
                crate::widgets::vdivider(ui);
                toolbar_clear_group(view, state, ui);
            } else {
                // 窄窗口两行：第一行过滤条件（搜索框吃满剩余宽度），第二行显示/字号/清空
                ui.column().w_fill().gap(4.0).children(|ui| {
                    ui.row()
                        .w_fill()
                        .gap(4.0)
                        .items_center()
                        .children(|ui| {
                            toolbar_dir_group(view, ui);
                            crate::widgets::vdivider(ui);
                            toolbar_search_group(view, ui);
                        });
                    ui.row()
                        .w_fill()
                        .gap(4.0)
                        .items_center()
                        .children(|ui| {
                            toolbar_display_group(view, ui);
                            ui.spacer();
                            toolbar_font_group(view, ui);
                            crate::widgets::vdivider(ui);
                            toolbar_clear_group(view, state, ui);
                        });
                });
            }
        });
}

fn toolbar_dir_group(view: &mut MessageLogView, ui: &mut Ui<'_>) {
    // 方向过滤：分段控件（选中态浅底，不用实心主色，避免与「发布」抢焦点）
    if let Some(dir) = crate::widgets::segmented(
        ui,
        view.dir,
        &[
            ("所有消息", DirFilter::All),
            ("已接收", DirFilter::Received),
            ("已发送", DirFilter::Sent),
        ],
    ) {
        view.dir = dir;
        view.nav_index = 0;
    }
}

fn toolbar_search_group(view: &mut MessageLogView, ui: &mut Ui<'_>) {
    let muted = ui.theme().muted_foreground;
    let mut query = view.query.clone();
    // 与发布栏主题框一致：去掉 cpui 输入框聚焦时的 3px 外焦点环，
    // 只保留 1px 主色边框
    let input_theme = crate::theme::input_theme(ui.theme());
    // 吃满行内剩余宽度：宽窗口下拉长，窄窗口两行布局里同样铺满第一行
    let input = ui.with_theme(input_theme, |ui| {
        ui.text_input(&mut query)
            .small()
            .icon(cpui::IconName::Search)
            .placeholder("筛选消息内容…")
            .clearable()
            .w_fill()
            .response()
    });
    if input.changed() {
        view.query = query.trim().to_string();
        view.nav_index = 0;
    }
    // Ctrl+F：显式把焦点给搜索框（autofocus 只在控件首次出现时生效，
    // 用过一次之后再按 Ctrl+F 就没反应了）
    if ui.action(crate::Action::FocusSearch) {
        ui.focus(&input);
    }
    // 匹配方式：筛选（隐藏不匹配）/ 高亮（全部显示并标出命中）
    if let Some(filter_mode) =
        crate::widgets::segmented(ui, view.filter_mode, &[("筛选", true), ("高亮", false)])
    {
        view.filter_mode = filter_mode;
        view.nav_index = 0;
    }
    // 命中计数 + ▲▼ 导航（仅高亮模式且有命中时）。
    // 筛选模式不再显示「筛选: N 条」——底部计数条已有「显示 N 条」。
    let total_hits = view.total_hits();
    if !view.filter_mode && !view.query.is_empty() && total_hits > 0 {
        let cur = view.nav_index % total_hits;
        // 仅显示 "当前/总数"（窄格式），给导航按钮省出宽度，避免单行工具栏被挤压换行
        ui.text(format_args!("{}/{}", cur + 1, total_hits))
            .text_sm()
            .text_color(muted);
        if ui
            .button("▲")
            .ghost()
            .small()
            .tooltip("上一个匹配")
            .clicked()
        {
            view.nav_index = view.nav_index.saturating_sub(1);
        }
        if ui
            .button("▼")
            .ghost()
            .small()
            .tooltip("下一个匹配")
            .clicked()
        {
            view.nav_index = view.nav_index.saturating_add(1);
        }
    }
}

fn toolbar_display_group(view: &mut MessageLogView, ui: &mut Ui<'_>) {
    ui.checkbox(&mut view.json_fmt, "JSON 格式化");
}

fn toolbar_font_group(view: &mut MessageLogView, ui: &mut Ui<'_>) {
    if ui
        .button("A-")
        .ghost()
        .small()
        .tooltip("缩小日志字号")
        .clicked()
    {
        view.font_size = (view.font_size - 2.0).max(8.0);
    }
    ui.text(format_args!("{:.0}", view.font_size)).text_sm();
    if ui
        .button("A+")
        .ghost()
        .small()
        .tooltip("放大日志字号")
        .clicked()
    {
        view.font_size = (view.font_size + 2.0).min(24.0);
    }
}

fn toolbar_clear_group(view: &mut MessageLogView, state: &mut AppState, ui: &mut Ui<'_>) {
    if ui
        .button("清空日志")
        .ghost()
        .small()
        .tooltip("清空全部消息")
        .clicked()
    {
        state.clear_entries();
        view.cache.clear_and_shrink();
        view.cache_key = None;
        view.widths.clear();
        view.widths.shrink_to_fit();
        view.context_entry = None;
        view.nav_index = 0;
    }
}

/// 右键菜单动作
enum ContextAction {
    Fill,
    Resend,
    Blacklist,
}

/// 指针位置 → 列表显示行下标（用于右键命中具体消息）。
fn row_at_pointer(
    pointer: (f32, f32),
    rect: cpui::Rect,
    offset: f32,
    row_h: f32,
    line_count: usize,
) -> Option<usize> {
    if row_h <= 0.0 || line_count == 0 {
        return None;
    }
    if pointer.0 < rect.x
        || pointer.0 > rect.x + rect.w
        || pointer.1 < rect.y
        || pointer.1 > rect.y + rect.h
    {
        return None;
    }
    let y = pointer.1 - rect.y + offset;
    if y < 0.0 {
        return None;
    }
    let row = (y / row_h).floor() as usize;
    (row < line_count).then_some(row)
}

/// 日志列表（固定行高的虚拟列表）。
fn render_list(
    view: &mut MessageLogView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    ui: &mut Ui<'_>,
    hl_bg: Color,
    hl_fg: Color,
) {
    let t = ui.theme();
    // 折行宽度：列表可用宽度减去左右留白（available_width 需要可变借用，先算）
    let wrap_width = (ui.available_width() - 16.0).max(120.0);
    let font = Font::mono(view.font_size);
    let key = CacheKey {
        query: view.query.clone(),
        dir: view.dir,
        filter_mode: view.filter_mode,
        font_size: view.font_size,
        json_fmt: view.json_fmt,
        wrap_width,
    };
    {
        let fs = ui.font_system();
        sync_cache(view, state, &key, fs, font);
    }

    let line_count = view.cache.total_lines;
    let row_h = (view.font_size * 1.45).max(14.0);
    // 默认始终自动滚动到最新消息（新消息到达时保持贴底；用户手动上滚后不强行拉回）
    let list = ui
        .list(line_count)
        .row_height(row_h)
        .fill()
        .stick_to_end();
    let entries = &state.entries;
    let resp: Response = list.show(|ui, row| {
        let line = {
            let fs = ui.font_system();
            let (cache, widths) = (&mut view.cache, &mut view.widths);
            cache.line_at(row, entries, &key, fs, font, widths)
        };
        if let Some(line) = line {
            // 左侧留白 8px（原版日志行的 px_2）
            ui.row().w_fill().px(8.0).children(|ui| {
                render_line(ui, &line, &t, hl_bg, hl_fg);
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

    // 右键定位消息 + 上下文菜单（复制主题/载荷、填入发布栏、重发）。
    // 列表响应只告诉「列表内发生了右键」，用指针坐标换算显示行再映射到消息。
    if resp.secondary_clicked() {
        view.context_entry = None;
        if let Some(pointer) = ui.input().pointer {
            let off = ui.scroll_offset(&resp);
            if let Some(line_ix) = row_at_pointer(pointer, resp.rect(), off, row_h, line_count) {
                if let Some(id) = view.cache.entry_id_at_line(line_ix) {
                    if let Some(entry) = state.entries.iter().rev().find(|e| e.id == id) {
                        view.context_entry = Some(entry.clone());
                    }
                }
            }
        }
    }
    if let Some(entry) = view.context_entry.clone() {
        let chosen = ui.context_menu(&resp).children(|ui| {
            let mut action = None;
            if ui.menu_item("复制主题").clicked() {
                ui.copy_text(entry.topic.clone());
            }
            if ui.menu_item("复制载荷").clicked() {
                ui.copy_text(entry.payload.clone());
            }
            ui.menu_separator();
            if ui.menu_item("填入发布栏").clicked() {
                action = Some(ContextAction::Fill);
            }
            if ui.menu_item("重发").clicked() {
                action = Some(ContextAction::Resend);
            }
            ui.menu_separator();
            if ui.menu_item("加入主题黑名单").clicked() {
                action = Some(ContextAction::Blacklist);
            }
            action
        });
        match chosen {
            None => view.context_entry = None,
            Some(Some(ContextAction::Fill)) => {
                state.draft = Some(DraftFill {
                    topic: Some(entry.topic.clone()),
                    payload: entry.payload.clone(),
                });
            }
            Some(Some(ContextAction::Resend)) => {
                if let Some(notice) = do_publish(state, mqtt, &entry.topic, &entry.payload) {
                    view.pending_notice = Some(notice);
                }
            }
            Some(Some(ContextAction::Blacklist)) => {
                if crate::blacklist::add(&mut state.topic_blacklist, &entry.topic) {
                    log::info!("加入主题黑名单: {}", entry.topic);
                    crate::widgets::dialogs::save_subscribe_config(state);
                }
            }
            Some(None) => {}
        }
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

    #[test]
    fn entry_id_at_line_skips_filtered_entries() {
        let mut cache = LogCache::new();
        cache.ids.extend([10, 11, 12]);
        cache.counts.extend([0, 3, 2]);
        assert_eq!(cache.entry_id_at_line(0), Some(11));
        assert_eq!(cache.entry_id_at_line(2), Some(11));
        assert_eq!(cache.entry_id_at_line(3), Some(12));
        assert_eq!(cache.entry_id_at_line(4), Some(12));
        assert_eq!(cache.entry_id_at_line(5), None);
    }

    #[test]
    fn row_at_pointer_maps_scrolled_content() {
        let rect = cpui::Rect::new(0.0, 10.0, 100.0, 50.0);
        // y=35 在列表内偏移 25px → 第 1 行；再向下滚 20px（一行）→ 第 2 行
        assert_eq!(row_at_pointer((10.0, 35.0), rect, 0.0, 20.0, 10), Some(1));
        assert_eq!(row_at_pointer((10.0, 35.0), rect, 20.0, 20.0, 10), Some(2));
        // 列表外、无效行高、超出总行数 → 不命中
        assert_eq!(row_at_pointer((10.0, 5.0), rect, 0.0, 20.0, 10), None);
        assert_eq!(row_at_pointer((10.0, 35.0), rect, 0.0, 20.0, 1), None);
        assert_eq!(row_at_pointer((10.0, 35.0), rect, 0.0, 0.0, 10), None);
    }
}