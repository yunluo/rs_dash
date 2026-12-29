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
use cpui::{Color, CursorIcon, Font, FontSystem, Key, Response, TextDirection, Ui};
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
    /// 是否为同一物理行的软换行续行（复制选区时续行间不补换行）
    soft_wrap: bool,
}

/// 日志文本选区端点：显示行号 + 行内字节偏移。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TextPos {
    row: usize,
    byte: usize,
}

/// 自由复制选区：anchor 是起点（按下位置），cursor 是活动端（拖动/Shift+点击）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextSelection {
    anchor: TextPos,
    cursor: TextPos,
}

impl TextSelection {
    /// 按文档顺序返回 (起点, 终点)。
    fn ordered(self) -> (TextPos, TextPos) {
        if self.anchor <= self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        }
    }

    fn is_empty(self) -> bool {
        self.anchor == self.cursor
    }

    /// 本行内被选中的字节区间（相对行文本）；无交集返回 None。
    fn range_in_row(self, row: usize, line_len: usize) -> Option<(usize, usize)> {
        let (start, end) = self.ordered();
        if row < start.row || row > end.row {
            return None;
        }
        let a = if row == start.row { start.byte } else { 0 };
        let b = if row == end.row { end.byte } else { line_len };
        let a = a.min(line_len);
        let b = b.min(line_len);
        (a < b).then_some((a, b))
    }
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

/// 有界 pretty-JSON 缓存（按消息 id）：同一个 payload 只在首次需要时格式化，
/// 之后查询词/字号/窗口宽度变化导致重建缓存时不再重复 parse/pretty。
/// 跨 rebuild 保留；消息头部裁剪或清空日志时同步淘汰，字节/条数双上限防内存膨胀。
const PRETTY_MAX_BYTES: usize = 8 * 1024 * 1024;
const PRETTY_MAX_ENTRIES: usize = 5000;
/// 单条格式化结果超过该值不缓存（避免一次占掉整个预算）；调用方届时临时格式化。
const PRETTY_MAX_SINGLE: usize = 256 * 1024;

#[derive(Default)]
struct PrettyJsonCache {
    by_id: HashMap<u64, String>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl PrettyJsonCache {
    fn ensure(&mut self, id: u64, payload: &str) {
        if self.by_id.contains_key(&id) {
            return;
        }
        let formatted = pretty_json(payload);
        if formatted.len() > PRETTY_MAX_SINGLE {
            return;
        }
        while self.by_id.len() >= PRETTY_MAX_ENTRIES
            || (self.bytes + formatted.len() > PRETTY_MAX_BYTES && !self.order.is_empty())
        {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(s) = self.by_id.remove(&old) {
                self.bytes = self.bytes.saturating_sub(s.len());
            }
        }
        self.bytes += formatted.len();
        self.order.push_back(id);
        self.by_id.insert(id, formatted);
    }

    fn get(&self, id: u64) -> Option<&str> {
        self.by_id.get(&id).map(String::as_str)
    }

    fn remove(&mut self, id: u64) {
        if let Some(s) = self.by_id.remove(&id) {
            self.bytes = self.bytes.saturating_sub(s.len());
            if let Some(pos) = self.order.iter().position(|x| *x == id) {
                self.order.remove(pos);
            }
        }
    }

    fn clear(&mut self) {
        self.by_id.clear();
        self.order.clear();
        self.bytes = 0;
    }

    fn clear_and_shrink(&mut self) {
        self.clear();
        self.by_id.shrink_to_fit();
        self.order.shrink_to_fit();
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
    /// 每条消息末行的绝对行号上界（单调递增）：配合 `base` 用二分定位显示行，
    /// 不再每行线性扫描 5000 条 counts
    ends: VecDeque<usize>,
    /// 头部已裁剪掉的消息行数（绝对行号起点）
    base: usize,
    /// 全部可见行总数（`counts` 之和）
    total_lines: usize,
    /// 行数 > 0 的消息条数（底部计数「显示 N 条」增量维护）
    visible: usize,
    /// 命中总数（工具栏计数增量维护）
    total_hits: usize,
    /// 可见消息的折行文本窗口缓存
    rendered: RenderedCache,
    /// pretty-JSON 缓存（按消息 id，跨 rebuild 保留）
    pretty: PrettyJsonCache,
}

impl LogCache {
    fn new() -> Self {
        Self {
            ids: VecDeque::new(),
            counts: VecDeque::new(),
            hits: VecDeque::new(),
            ends: VecDeque::new(),
            base: 0,
            total_lines: 0,
            visible: 0,
            total_hits: 0,
            rendered: RenderedCache::new(),
            pretty: PrettyJsonCache::default(),
        }
    }

    /// 清空行元数据与可见行缓存（保留 pretty 缓存，供 rebuild 复用）
    fn clear_metrics(&mut self) {
        self.ids.clear();
        self.counts.clear();
        self.hits.clear();
        self.ends.clear();
        self.base = 0;
        self.total_lines = 0;
        self.visible = 0;
        self.total_hits = 0;
        self.rendered.clear();
    }

    /// 清空并释放全部缓冲区容量（「清空日志」/ state 被清空时调用）
    fn clear_and_shrink(&mut self) {
        self.clear_metrics();
        self.pretty.clear_and_shrink();
        self.ids.shrink_to_fit();
        self.counts.shrink_to_fit();
        self.hits.shrink_to_fit();
        self.ends.shrink_to_fit();
        self.rendered.clear_and_shrink();
    }

    /// 追加一条消息的行元数据（保持 ends / 计数器同步）
    fn push_metric(&mut self, id: u64, count: usize, hits: usize) {
        let end = match self.ends.back() {
            Some(&last) => last + count,
            None => self.base + count,
        };
        self.ends.push_back(end);
        self.ids.push_back(id);
        self.counts.push_back(count);
        self.hits.push_back(hits);
        self.total_lines += count;
        if count > 0 {
            self.visible += 1;
        }
        self.total_hits += hits;
    }

    /// 头部裁剪掉最早一条消息的行元数据；返回被移除的消息 id
    fn pop_front_metric(&mut self) -> Option<u64> {
        let id = self.ids.pop_front()?;
        let n = self.counts.pop_front().unwrap_or(0);
        let hits = self.hits.pop_front().unwrap_or(0);
        self.ends.pop_front();
        self.base += n;
        self.total_lines = self.total_lines.saturating_sub(n);
        if n > 0 {
            self.visible = self.visible.saturating_sub(1);
        }
        self.total_hits = self.total_hits.saturating_sub(hits);
        if self.ids.is_empty() {
            self.base = 0;
        }
        Some(id)
    }

    /// 显示行下标 → (消息在 cache 中的下标, 行在该消息内的下标)。
    /// 用单调的 `ends` 二分查找，O(log n)。
    fn locate(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.total_lines {
            return None;
        }
        let target = self.base + row;
        let idx = self.ends.partition_point(|&end| end <= target);
        if idx >= self.ids.len() {
            return None;
        }
        let prev_end = if idx == 0 { self.base } else { self.ends[idx - 1] };
        Some((idx, target - prev_end))
    }

    /// 显示行下标 → 所属消息 id（`counts` 里 0 行的消息自动跳过）
    fn entry_id_at_line(&self, line: usize) -> Option<u64> {
        self.locate(line).map(|(idx, _)| self.ids[idx])
    }

    /// 取显示行（不可见/超出范围返回 None）；缺缓存时生成该消息的折行文本。
    /// 返回缓存内的引用，调用方无需 clone 整行（含 String + Vec）。
    fn line_at(
        &mut self,
        row: usize,
        entries: &VecDeque<MsgEntry>,
        key: &CacheKey,
        fs: &FontSystem,
        font: Font,
        widths: &mut HashMap<char, f32>,
    ) -> Option<&LogLine> {
        let (idx, line_ix) = self.locate(row)?;
        let e = entries.get(idx)?;
        if self.rendered.get(e.id).is_none() {
            let lines = {
                // 缓存未命中（超大 JSON 不缓存）时临时格式化，保持与缓存命中时一致的显示
                let temp;
                let payload_text = if key.json_fmt {
                    self.pretty.ensure(e.id, &e.payload);
                    match self.pretty.get(e.id) {
                        Some(s) => s,
                        None => {
                            temp = pretty_json(&e.payload);
                            temp.as_str()
                        }
                    }
                } else {
                    e.payload.as_str()
                };
                message_lines(
                    e,
                    payload_text,
                    &key.query,
                    &key.query_lower,
                    fs,
                    font,
                    key.wrap_width,
                    widths,
                )
            };
            self.rendered.insert(e.id, lines);
        }
        self.rendered.get(e.id).and_then(|ls| ls.get(line_ix))
    }
}

/// 重建缓存所需的参数（任一变化即整体重建）
#[derive(Clone, PartialEq)]
struct CacheKey {
    query: String,
    /// `query` 的小写形式（大小写不敏感匹配时复用，避免每条消息重复 to_lowercase）
    query_lower: String,
    dir: DirFilter,
    filter_mode: bool,
    font_size: f32,
    json_fmt: bool,
    wrap_width: f32,
}

impl CacheKey {
    fn from_view(view: &MessageLogView, wrap_width: f32) -> Self {
        // 输入框保留用户原样输入（含尾部空格，打字时不会被回写 trim 掉）；
        // 实际生效的查询词去掉首尾空白。
        let query = view.query.trim();
        Self {
            query: query.to_string(),
            query_lower: query.to_lowercase(),
            dir: view.dir,
            filter_mode: view.filter_mode,
            font_size: view.font_size,
            json_fmt: view.json_fmt,
            wrap_width,
        }
    }

    /// 与当前视图状态一致（不分配，用于每帧免构造 CacheKey）。
    fn matches_view(&self, view: &MessageLogView, wrap_width: f32) -> bool {
        self.dir == view.dir
            && self.filter_mode == view.filter_mode
            && self.font_size == view.font_size
            && self.json_fmt == view.json_fmt
            && self.wrap_width == wrap_width
            && self.query == view.query.trim()
    }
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
    /// 右键菜单指向的消息 id（菜单打开期间按 id 借用 entries，
    /// 不再每帧克隆整条消息；id 全局单调递增，日志裁剪/清空后自然失效）
    context_id: Option<u64>,
    /// 日志文本选区（拖动/双击/三击/Ctrl+C 自由复制）
    selection: Option<TextSelection>,
    /// 主键按下后正在拖选
    selecting: bool,
    /// 已跟随到的最新消息 id（新消息到达时强制滚到底，见 render_list）
    followed_id: u64,
    /// 右键「重发」被拦截时的提示（由 RootApp 转交 DialogsView 弹窗）
    pub pending_notice: Option<PublishNotice>,
    /// 上一帧日志列表矩形（仅无头测试用来定位指针）
    #[cfg(test)]
    last_list_rect: Option<cpui::Rect>,
    /// 上一帧日志列表是否停在末尾（仅无头测试用来验证自动贴底）
    #[cfg(test)]
    last_at_end: Option<bool>,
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
            context_id: None,
            selection: None,
            selecting: false,
            followed_id: 0,
            pending_notice: None,
            #[cfg(test)]
            last_list_rect: None,
            #[cfg(test)]
            last_at_end: None,
        }
    }
}

impl MessageLogView {
    pub fn new() -> Self {
        Self::default()
    }

    /// 命中总数（当前可见集合内；增量维护）
    fn total_hits(&self) -> usize {
        self.cache.total_hits
    }

    /// 可见消息条数（筛选模式下行数为 0 的消息不计入；增量维护）
    fn visible_count(&self) -> usize {
        self.cache.visible
    }
}

/// 分隔线宽度（与 py 版 `"─" * 50` 一致）
const SEPARATOR_WIDTH: usize = 50;

/// 分隔线文本：50 个「─」（每个 3 字节 UTF-8），预拼成常量避免每次 `repeat` 分配
const SEPARATOR: &str = concat!(
    "──────────",
    "──────────",
    "──────────",
    "──────────",
    "──────────",
);
/// 分隔线的字节长度
const SEPARATOR_BYTES: usize = SEPARATOR_WIDTH * 3;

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
    let block = format!("{header}\n{payload}\n{SEPARATOR}");
    (block, offset)
}

/// 大小写不敏感查找，返回 (start, end) 字节区间（保证落在 UTF-8 边界）。
/// 大小写折叠改变字节长度时退化为大小写敏感查找，避免越界。
///
/// `q_lower` 是调用方预先算好的 `q.to_lowercase()`，避免每条消息重复折叠查询词；
/// `text_lower` 可选：调用方已把 text 折叠过时直接复用，省一次 `to_lowercase()` 分配。
fn find_ranges_with(
    text: &str,
    q: &str,
    q_lower: &str,
    text_lower: Option<&str>,
) -> Vec<(usize, usize)> {
    if q.is_empty() {
        return Vec::new();
    }
    let lower = match text_lower {
        Some(s) => std::borrow::Cow::Borrowed(s),
        None => std::borrow::Cow::Owned(text.to_lowercase()),
    };
    if lower.len() != text.len() {
        return text
            .match_indices(q)
            .map(|(i, m)| (i, i + m.len()))
            .collect();
    }
    // 总字节数相等不代表逐字符一一对应：个别字符小写后变长/变短恰好抵消
    // （如 'İ' 2→3 字节 + 'Å' 3→2 字节），lower 的匹配偏移可能落在原文字符中间。
    // 逐个校验命中边界，不满足就退化为大小写敏感查找，避免后续切片 panic。
    let mut out = Vec::new();
    for (i, m) in lower.match_indices(q_lower) {
        if !text.is_char_boundary(i) || !text.is_char_boundary(i + m.len()) {
            return text
                .match_indices(q)
                .map(|(i, m)| (i, i + m.len()))
                .collect();
        }
        out.push((i, i + m.len()));
    }
    out
}

/// 便捷包装：测试用，内部现算小写查询词。
#[cfg(test)]
fn find_ranges(text: &str, q: &str) -> Vec<(usize, usize)> {
    let ql = q.to_lowercase();
    find_ranges_with(text, q, &ql, None)
}

fn pretty_json(payload: &str) -> String {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| payload.to_string())
}

/// 单字符宽度：ASCII 走等宽字体的 `cell` 宽度（免查表/免分配），非 ASCII 按字符缓存。
struct CharWidths<'a> {
    fs: &'a FontSystem,
    font: Font,
    cell: f32,
    map: &'a mut HashMap<char, f32>,
}

impl<'a> CharWidths<'a> {
    fn new(
        fs: &'a FontSystem,
        font: Font,
        map: &'a mut HashMap<char, f32>,
    ) -> Self {
        Self {
            fs,
            font,
            cell: fs.metrics(font).cell.max(1.0),
            map,
        }
    }

    fn width(&mut self, ch: char) -> f32 {
        // 可见 ASCII 在等宽字体下宽度恒为 cell；控制字符（如 \t）走测量路径保持旧行为
        if ch.is_ascii_graphic() || ch == ' ' {
            return self.cell;
        }
        if let Some(&w) = self.map.get(&ch) {
            return w;
        }
        let w = self.fs.measure(self.font, &ch.to_string()).max(1.0);
        self.map.insert(ch, w);
        w
    }
}

/// 按宽度折行，返回每行在原文中的字节区间（相对 `base` 的绝对偏移）。
/// 拉丁文优先在空格处断行，CJK 逐字断行。
///
/// 单次扫描累加宽度（旧实现每行都对剩余整串重新测宽，长 payload 下是 O(n²)）。
fn wrap_ranges(
    widths: &mut CharWidths<'_>,
    s: &str,
    base: usize,
    max_w: f32,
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
            let cw = widths.width(ch);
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
    widths: &mut CharWidths<'_>,
    max_w: f32,
) -> Vec<LogLine> {
    let mut lines = Vec::new();
    // 物理行偏移单趟累加（旧实现每个物理行都从头数一遍，多行 payload 下是 O(行数²)）
    let mut base = 0usize;
    for phys in block.split('\n') {
        let phys_base = base;
        base += phys.len() + 1;
        for (piece, (a, b)) in wrap_ranges(widths, phys, phys_base, max_w)
            .into_iter()
            .enumerate()
        {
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
            lines.push(LogLine {
                text,
                segs,
                soft_wrap: piece > 0,
            });
        }
    }
    lines
}

/// 一条消息的样式分段（时间/箭头/主题灰，payload 正文 + 命中高亮，分隔线淡）。
fn message_spans(
    e: &MsgEntry,
    payload_text: &str,
    payload_offset: usize,
    query: &str,
    query_lower: &str,
) -> Vec<(usize, usize, SegStyle)> {
    let arrow = if e.sent { "→" } else { "←" };
    let time_end = crate::time_util::TIMESTAMP_BYTES + 2; // "[time]" 全 ASCII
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
        find_ranges_with(payload_text, query, query_lower, None)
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
    spans.push((
        sep_start,
        block_len(payload_offset, payload_text),
        SegStyle::Dim,
    ));
    spans
}

/// 整块文本长度（与 format_block 一致）；`payload_offset` 即头部行长 + 1。
fn block_len(payload_offset: usize, payload_text: &str) -> usize {
    // payload_offset = header.len() + 1
    (payload_offset - 1) + 1 + payload_text.len() + 1 + SEPARATOR_BYTES
}

/// 大小写不敏感子串包含：两边都是 ASCII 时按字节扫描（零分配），
/// 否则折叠整串后比较（与 find_ranges 同口径）。
fn contains_ignore_case(hay: &str, needle: &str, needle_lower: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if hay.is_ascii() && needle_lower.is_ascii() {
        let h = hay.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h
            .windows(n.len())
            .any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b));
    }
    hay.to_lowercase().contains(needle_lower)
}

/// 消息是否通过当前过滤条件。
///
/// `query_lower` 是 `query.to_lowercase()`（预计算，避免每条消息重复折叠）；
/// 大小写不敏感匹配与高亮模式 `find_ranges` 口径一致。
fn passes(
    dir: DirFilter,
    filter_mode: bool,
    query: &str,
    query_lower: &str,
    e: &MsgEntry,
) -> bool {
    let dir_ok = match dir {
        DirFilter::All => true,
        DirFilter::Received => !e.sent,
        DirFilter::Sent => e.sent,
    };
    if !dir_ok {
        return false;
    }
    if filter_mode && !query.is_empty() {
        contains_ignore_case(&e.payload, query, query_lower)
            || contains_ignore_case(&e.topic, query, query_lower)
    } else {
        true
    }
}

/// 把一条消息转成显示行。`payload_text` 由调用方传入（可能已 pretty 格式化）。
#[allow(clippy::too_many_arguments)]
fn message_lines(
    e: &MsgEntry,
    payload_text: &str,
    query: &str,
    query_lower: &str,
    fs: &FontSystem,
    font: Font,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> Vec<LogLine> {
    let (block, payload_offset) = format_block(&e.time.timestamp(), arrow_of(e), &e.topic, payload_text);
    let spans = message_spans(e, payload_text, payload_offset, query, query_lower);
    let mut cw = CharWidths::new(fs, font, widths);
    build_lines(&block, &spans, &mut cw, max_w)
}

/// 只统计一条消息折行后的总行数与命中数（不生成/保留行文本），
/// 供行元数据缓存使用；可见时再按需生成对应消息的 `LogLine`。
///
/// 直接按「头部 / payload 各物理行 / 分隔线」逐段计行，不再拼整块字符串。
#[allow(clippy::too_many_arguments)]
fn message_metrics(
    e: &MsgEntry,
    payload_text: &str,
    query: &str,
    query_lower: &str,
    fs: &FontSystem,
    font: Font,
    max_w: f32,
    widths: &mut HashMap<char, f32>,
) -> (usize, usize) {
    let mut cw = CharWidths::new(fs, font, widths);
    let header = format!("[{}] {} {}", e.time.timestamp(), arrow_of(e), e.topic);
    let mut lines = wrap_ranges(&mut cw, &header, 0, max_w).len();
    for phys in payload_text.split('\n') {
        lines += wrap_ranges(&mut cw, phys, 0, max_w).len();
    }
    lines += wrap_ranges(&mut cw, SEPARATOR, 0, max_w).len();
    let hits = find_ranges_with(payload_text, query, query_lower, None).len();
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
///
/// 参数未变时零分配（不构造 `CacheKey`）；变化时才生成新的 `CacheKey`。
fn sync_cache(
    view: &mut MessageLogView,
    state: &AppState,
    wrap_width: f32,
    fs: &FontSystem,
    font: Font,
) {
    let up_to_date = view
        .cache_key
        .as_ref()
        .is_some_and(|k| k.matches_view(view, wrap_width));
    if !up_to_date {
        let key = CacheKey::from_view(view, wrap_width);
        rebuild_cache(view, state, &key, fs, font);
        view.cache_key = Some(key);
        return;
    }
    // 缓存比 state 还新（state 被清空重填）→ 整体重建
    if let (Some(cl), Some(last)) = (view.cache.ids.back().copied(), state.entries.back()) {
        if cl > last.id {
            let key = CacheKey::from_view(view, wrap_width);
            rebuild_cache(view, state, &key, fs, font);
            view.cache_key = Some(key);
            return;
        }
    }
    // 参数未变：直接复用现有 CacheKey（不做任何分配）
    let key = match view.cache_key.as_ref() {
        Some(k) => k,
        None => return,
    };
    let dir = view.dir;
    let filter_mode = view.filter_mode;
    let json_fmt = view.json_fmt;
    let query = key.query.as_str();
    let query_lower = key.query_lower.as_str();
    let cache = &mut view.cache;
    let widths = &mut view.widths;
    // 头部裁剪：state 丢弃了最旧的消息
    if let Some(first) = state.entries.front() {
        let mut trimmed = false;
        while let Some(&cid) = cache.ids.front() {
            if cid < first.id {
                cache.pop_front_metric();
                cache.rendered.remove(cid);
                cache.pretty.remove(cid);
                trimmed = true;
            } else {
                break;
            }
        }
        if trimmed {
            // 行号整体前移，旧选区已不对应原文
            view.selection = None;
            view.selecting = false;
        }
    } else {
        cache.clear_and_shrink();
        view.selection = None;
        view.selecting = false;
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
        if !passes(dir, filter_mode, query, query_lower, e) {
            cache.push_metric(e.id, 0, 0);
            continue;
        }
        let temp;
        let payload_text = if json_fmt {
            cache.pretty.ensure(e.id, &e.payload);
            match cache.pretty.get(e.id) {
                Some(s) => s,
                None => {
                    temp = pretty_json(&e.payload);
                    temp.as_str()
                }
            }
        } else {
            e.payload.as_str()
        };
        let (n, hits) = message_metrics(e, payload_text, query, query_lower, fs, font, key.wrap_width, widths);
        cache.push_metric(e.id, n, hits);
    }
}

/// 整体重建行缓存（pretty-JSON 缓存跨重建保留）。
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
    let query = key.query.as_str();
    let query_lower = key.query_lower.as_str();
    // 查询/过滤/字号/换行宽度变化后行号整体改变，旧选区作废
    view.selection = None;
    view.selecting = false;
    let cache = &mut view.cache;
    let widths = &mut view.widths;
    cache.clear_metrics();
    widths.clear();
    for e in &state.entries {
        if !passes(dir, filter_mode, query, query_lower, e) {
            cache.push_metric(e.id, 0, 0);
            continue;
        }
        let temp;
        let payload_text = if json_fmt {
            cache.pretty.ensure(e.id, &e.payload);
            match cache.pretty.get(e.id) {
                Some(s) => s,
                None => {
                    temp = pretty_json(&e.payload);
                    temp.as_str()
                }
            }
        } else {
            e.payload.as_str()
        };
        let (n, hits) = message_metrics(e, payload_text, query, query_lower, fs, font, key.wrap_width, widths);
        cache.push_metric(e.id, n, hits);
    }
    view.cache_key = Some(key.clone());
}

/// 把一行按「样式分段 + 选区边界」切成不重叠的连续区间：
/// 每段返回 (起, 止, 样式, 是否选中)。选区与样式分段互不干扰，
/// 命中高亮（Match）与选区底色可同时生效。
fn line_runs(line: &LogLine, sel: Option<(usize, usize)>) -> Vec<(usize, usize, SegStyle, bool)> {
    let len = line.text.len();
    // 样式分段：先按 segs 铺满整行（未覆盖的空隙按 Normal 处理）
    let mut styled: Vec<(usize, usize, SegStyle)> = Vec::new();
    let mut pos = 0usize;
    for &(a, b, st) in &line.segs {
        let a = a.min(len);
        let b = b.min(len);
        if a > pos {
            styled.push((pos, a, SegStyle::Normal));
        }
        if b > a {
            styled.push((a, b, st));
        }
        pos = pos.max(b);
    }
    if pos < len {
        styled.push((pos, len, SegStyle::Normal));
    }
    if len == 0 {
        return Vec::new();
    }
    let sel = sel.and_then(|(a, b)| {
        let a = a.min(len);
        let b = b.min(len);
        (a < b).then_some((a, b))
    });
    let Some((sa, sb)) = sel else {
        return styled.into_iter().map(|(a, b, st)| (a, b, st, false)).collect();
    };
    // 用样式边界 ∪ 选区边界切分：每段要么整体选中，要么整体未选中
    let mut cuts = vec![0usize, len, sa, sb];
    for &(a, b, _) in &styled {
        cuts.push(a);
        cuts.push(b);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::with_capacity(cuts.len());
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a >= b {
            continue;
        }
        let mid = (a + b) / 2;
        let st = styled
            .iter()
            .find(|&&(x, y, _)| x <= mid && mid < y)
            .map(|&(_, _, st)| st)
            .unwrap_or(SegStyle::Normal);
        let selected = a >= sa && b <= sb;
        out.push((a, b, st, selected));
    }
    out
}

/// 渲染一行（按样式分段上色 + 选区底色）。
///
/// 无选区时走零分配快速路径：直接按 `line.segs` 绘制（可见行每帧都会走这里）；
/// 只有存在非空选区时才调用 [`line_runs`] 切分区间。
fn render_line(
    ui: &mut Ui<'_>,
    line: &LogLine,
    t: &cpui::Theme,
    hl_bg: Color,
    hl_fg: Color,
    font_size: f32,
    sel: Option<(usize, usize)>,
) {
    let sent_color = t.accent;
    let recv_color = t.success;
    let len = line.text.len();
    // 钳制选区并忽略空选区：空选区同样走无分配路径
    let sel = sel.and_then(|(a, b)| {
        let a = a.min(len);
        let b = b.min(len);
        (a < b).then_some((a, b))
    });
    // 选区底色：主题选中色与前景色轻混，和搜索命中黄/橙区分开
    let sel_bg = t.selection.mix(t.foreground, 0.22);
    ui.rich_text::<()>(|rt| {
        let Some((sa, sb)) = sel else {
            let mut pos = 0usize;
            for &(a, b, style) in &line.segs {
                if a > pos {
                    rt.text(&line.text[pos..a]).mono();
                }
                let run = rt.text(&line.text[a..b]).mono();
                let run = match style {
                    SegStyle::Muted => run.muted(),
                    SegStyle::Dir(sent) => {
                        run.text_color(if sent { sent_color } else { recv_color })
                    }
                    SegStyle::Normal => run,
                    SegStyle::Match => run.bg(hl_bg).text_color(hl_fg),
                    SegStyle::Dim => run.text_color(t.border),
                };
                let _ = run;
                pos = b;
            }
            if pos < len {
                rt.text(&line.text[pos..]).mono();
            }
            return;
        };
        for (a, b, style, selected) in line_runs(line, Some((sa, sb))) {
            let run = rt.text(&line.text[a..b]).mono();
            let run = match style {
                SegStyle::Muted => run.muted(),
                SegStyle::Dir(sent) => {
                    run.text_color(if sent { sent_color } else { recv_color })
                }
                SegStyle::Normal => run,
                SegStyle::Match => run.bg(hl_bg).text_color(hl_fg),
                SegStyle::Dim => run.text_color(t.border),
            };
            // 选区底色在命中高亮之上覆盖，保持可见
            let _ = if selected { run.bg(sel_bg) } else { run };
        }
    })
    .text_size(font_size);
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
    // 与发布栏主题框一致：去掉 cpui 输入框聚焦时的 3px 外焦点环，
    // 只保留 1px 主色边框
    let input_theme = crate::theme::input_theme(ui.theme());
    // 吃满行内剩余宽度：宽窗口下拉长，窄窗口两行布局里同样铺满第一行。
    // 直接绑定 view.query（原实现每帧先 clone 一份查询词再回写，纯属浪费；
    // 输入原样保留含尾部空格，trim 在匹配侧做）
    let input = ui.with_theme(input_theme, |ui| {
        ui.text_input(&mut view.query)
            .small()
            .icon(cpui::IconName::Search)
            .placeholder("筛选消息内容…")
            .clearable()
            .w_fill()
            .response()
    });
    if input.changed() {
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
        view.context_id = None;
        view.selection = None;
        view.selecting = false;
        view.nav_index = 0;
    }
}

/// 右键菜单动作
enum ContextAction {
    CopySelection,
    Fill,
    Resend,
    Blacklist,
}

/// 按 id 二分定位消息（id 全局单调递增，entries 保持升序；
/// 原实现右键定位与重发都从头线性扫，这里一并换成二分）。
fn entry_by_id(entries: &VecDeque<MsgEntry>, id: u64) -> Option<&MsgEntry> {
    let ix = entries.binary_search_by(|e| e.id.cmp(&id)).ok()?;
    entries.get(ix)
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

/// 把指针位置换算成日志文本位置：`clamp` 为 true 时允许指针拖出列表（行钳制到
/// 首/末行），false 时只命中列表矩形内的位置。`content_left` 是行文字左缘
/// （列表左缘 + 8px 内边距）。
#[allow(clippy::too_many_arguments)]
fn pointer_text_pos(
    pointer: (f32, f32),
    rect: cpui::Rect,
    offset: f32,
    row_h: f32,
    line_count: usize,
    clamp: bool,
    content_left: f32,
    cache: &mut LogCache,
    widths: &mut HashMap<char, f32>,
    entries: &VecDeque<MsgEntry>,
    key: &CacheKey,
    fs: &FontSystem,
    font: Font,
) -> Option<TextPos> {
    if line_count == 0 || row_h <= 0.0 {
        return None;
    }
    let row = if clamp {
        let y = pointer.1 - rect.y + offset;
        let row = (y.max(0.0) / row_h).floor() as usize;
        row.min(line_count - 1)
    } else {
        row_at_pointer(pointer, rect, offset, row_h, line_count)?
    };
    let local_x = pointer.0 - content_left;
    // line_at 返回缓存内的引用，无需 clone 整行文本
    let byte = match cache.line_at(row, entries, key, fs, font, widths) {
        Some(line) if !line.text.is_empty() => {
            fs.index_at(font, &line.text, TextDirection::Ltr, local_x)
                .min(line.text.len())
        }
        _ => 0,
    };
    Some(TextPos { row, byte })
}

/// 取选区对应的纯文本：行间补换行，但软换行的续行之间不补（还原物理行）。
#[allow(clippy::too_many_arguments)]
fn selection_text(
    selection: TextSelection,
    cache: &mut LogCache,
    widths: &mut HashMap<char, f32>,
    entries: &VecDeque<MsgEntry>,
    key: &CacheKey,
    fs: &FontSystem,
    font: Font,
    line_count: usize,
) -> String {
    let (start, end) = selection.ordered();
    if line_count == 0 || start.row >= line_count || selection.is_empty() {
        return String::new();
    }
    let last_row = end.row.min(line_count - 1);
    let mut out = String::new();
    for row in start.row..=last_row {
        let Some(line) = cache.line_at(row, entries, key, fs, font, widths) else {
            continue;
        };
        if row > start.row && !line.soft_wrap {
            out.push('\n');
        }
        if let Some((a, b)) = selection.range_in_row(row, line.text.len()) {
            out.push_str(&line.text[a..b]);
        }
    }
    out
}

/// 是否为可双击选中的「词」字符（字母数字/下划线；CJK 也算字母数字）。
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 双击选词：返回 `byte` 所在词的字节区间（标点按连续标点、空白按单字符）。
fn word_range_at(text: &str, byte: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut at = byte.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    let idx = if at == text.len() {
        text.char_indices().last().map(|(i, _)| i).unwrap_or(0)
    } else {
        at
    };
    let ch = text[idx..].chars().next().unwrap_or(' ');
    let word = is_word_char(ch);
    let same_kind = |c: char| {
        if word {
            is_word_char(c)
        } else {
            !c.is_whitespace() && !is_word_char(c)
        }
    };
    let mut start = idx;
    while start > 0 {
        let Some((prev, c)) = text[..start].char_indices().last() else {
            break;
        };
        if same_kind(c) {
            start = prev;
        } else {
            break;
        }
    }
    let mut end = idx + ch.len_utf8();
    while end < text.len() {
        let c = text[end..].chars().next().unwrap_or(' ');
        if same_kind(c) {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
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
    {
        let fs = ui.font_system();
        sync_cache(view, state, wrap_width, fs, font);
    }
    // 临时移出 cache_key 供本帧借用（不做 clone，函数末尾放回）
    let Some(key) = view.cache_key.take() else {
        return;
    };

    let line_count = view.cache.total_lines;
    let row_h = (view.font_size * 1.45).max(14.0);
    let font_size = view.font_size;
    let selection = view.selection;
    // 自动滑动到最新消息：新消息一到达就滚到底（与原 py 版「自动滚动」一致，
    // 即使刚才在翻阅历史也跟着走），否则只看最新一条。
    // 静止时保留用户的手动滚动位置；stick_to_end 负责窗口/分栏尺寸变化后仍贴底。
    let list = ui
        .list(line_count)
        .row_height(row_h)
        .fill()
        .stick_to_end();
    let entries = &state.entries;
    let resp: Response = list.show(|ui, row| {
        let fs = ui.font_system();
        let (cache, widths) = (&mut view.cache, &mut view.widths);
        if let Some(line) = cache.line_at(row, entries, &key, fs, font, widths) {
            let sel = selection.and_then(|s| s.range_in_row(row, line.text.len()));
            // 左侧留白 8px（原版日志行的 px_2）
            ui.row().w_fill().px(8.0).children(|ui| {
                render_line(ui, line, &t, hl_bg, hl_fg, font_size, sel);
            });
        }
    });
    // 有新消息（id 递增）→ 本帧直接滚到末尾；键盘 Home/PgUp 在下面处理，仍优先于跟随
    if let Some(newest) = entries.back().map(|e| e.id) {
        if newest != view.followed_id {
            view.followed_id = newest;
            ui.scroll_to_end(&resp);
        }
    }

    // 键盘滚动：Home/End/PgUp/PgDn（输入框聚焦时按键被输入框优先消费）
    #[cfg(test)]
    {
        view.last_at_end = Some(ui.is_scrolled_to_end(&resp));
    }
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

    // —— 文本自由复制：按下拖选 / 双击选词 / 三击选行 / Ctrl+A 全选 / Ctrl+C 复制 ——
    let rect = resp.rect();
    #[cfg(test)]
    {
        view.last_list_rect = Some(rect);
    }
    let off = ui.scroll_offset(&resp);
    let content_left = rect.x + 8.0;
    let pointer = ui.input().pointer;
    // 悬停在日志正文上显示文本光标（右侧 10px 留给滚动条）
    if resp.hovered()
        && pointer.is_some_and(|p| p.0 <= rect.right() - 10.0)
    {
        ui.set_cursor(CursorIcon::Text);
    }
    let fs = ui.font_system().clone();
    if line_count > 0 {
        // 按下：在列表正文区域开始新选区（右侧 10px 留给滚动条，不触发选择）
        if resp.hovered() && ui.input().pressed {
            if let Some(p) = pointer.filter(|p| p.0 <= rect.right() - 10.0) {
                let pos = pointer_text_pos(
                    p,
                    rect,
                    off,
                    row_h,
                    line_count,
                    false,
                    content_left,
                    &mut view.cache,
                    &mut view.widths,
                    entries,
                    &key,
                    &fs,
                    font,
                );
                if let Some(pos) = pos {
                    let extend = ui.input().shift;
                    if extend {
                        if let Some(sel) = &mut view.selection {
                            sel.cursor = pos;
                        } else {
                            view.selection = Some(TextSelection {
                                anchor: pos,
                                cursor: pos,
                            });
                        }
                    } else {
                        view.selection = Some(TextSelection {
                            anchor: pos,
                            cursor: pos,
                        });
                    }
                    view.selecting = true;
                }
            }
        }
        // 拖动：扩展选区（指针可拖出列表，行/字节自动钳制）
        if view.selecting && ui.input().down {
            if let Some(p) = pointer {
                let pos = pointer_text_pos(
                    p,
                    rect,
                    off,
                    row_h,
                    line_count,
                    true,
                    content_left,
                    &mut view.cache,
                    &mut view.widths,
                    entries,
                    &key,
                    &fs,
                    font,
                );
                if let (Some(pos), Some(sel)) = (pos, &mut view.selection) {
                    sel.cursor = pos;
                }
            }
        }
        // 松开：双击选词、三击选行；单击且无选区则清空
        if ui.input().released && view.selecting {
            view.selecting = false;
            if resp.clicked() {
                let clicks = resp.clicks();
                if clicks >= 2 {
                    if let Some(sel) = view.selection {
                        let pos = sel.cursor;
                        if clicks >= 3 {
                            // 三击：整行
                            view.selection = Some(TextSelection {
                                anchor: TextPos { row: pos.row, byte: 0 },
                                cursor: TextPos {
                                    row: pos.row,
                                    byte: usize::MAX,
                                },
                            });
                        } else if let Some((a, b)) = view
                            .cache
                            .line_at(
                                pos.row,
                                entries,
                                &key,
                                &fs,
                                font,
                                &mut view.widths,
                            )
                            .map(|line| word_range_at(&line.text, pos.byte))
                        {
                            view.selection = Some(TextSelection {
                                anchor: TextPos { row: pos.row, byte: a },
                                cursor: TextPos { row: pos.row, byte: b },
                            });
                        }
                    }
                } else if view.selection.is_some_and(|s| s.is_empty()) {
                    view.selection = None;
                }
            } else if view.selection.is_some_and(|s| s.is_empty()) {
                view.selection = None;
            }
        }
        // Ctrl+A 全选 / Ctrl+C 复制（输入框聚焦时这些键已被输入框优先消费）
        if ui.key_pressed(Key::SelectAll) {
            view.selection = Some(TextSelection {
                anchor: TextPos { row: 0, byte: 0 },
                cursor: TextPos {
                    row: line_count - 1,
                    byte: usize::MAX,
                },
            });
        }
        if ui.key_pressed(Key::Copy) {
            if let Some(sel) = view.selection.filter(|s| !s.is_empty()) {
                let text = selection_text(
                    sel,
                    &mut view.cache,
                    &mut view.widths,
                    entries,
                    &key,
                    &fs,
                    font,
                    line_count,
                );
                if !text.is_empty() {
                    ui.copy_text(text);
                }
            }
        }
    } else if ui.input().pressed || ui.input().released {
        view.selection = None;
        view.selecting = false;
    }

    // 右键定位消息 + 上下文菜单（复制主题/载荷、填入发布栏、重发）。
    // 列表响应只告诉「列表内发生了右键」，用指针坐标换算显示行再映射到消息 id；
    // 菜单打开期间每帧只按 id 借用 entries（原来每帧克隆整条消息，payload 最多 64KB）
    if resp.secondary_clicked() {
        view.context_id = None;
        if let Some(pointer) = ui.input().pointer {
            let off = ui.scroll_offset(&resp);
            if let Some(line_ix) = row_at_pointer(pointer, resp.rect(), off, row_h, line_count) {
                view.context_id = view.cache.entry_id_at_line(line_ix);
            }
        }
    }
    let ctx_id = view.context_id;
    if let Some(id) = ctx_id {
        let chosen = ui.context_menu(&resp).children(|ui| {
            let entry = entry_by_id(entries, id);
            let mut action = None;
            if view.selection.is_some_and(|s| !s.is_empty())
                && ui.menu_item("复制选中内容").clicked()
            {
                action = Some(ContextAction::CopySelection);
            }
            if let Some(e) = entry {
                if ui.menu_item("复制主题").clicked() {
                    ui.copy_text(&e.topic);
                }
                if ui.menu_item("复制载荷").clicked() {
                    ui.copy_text(&e.payload);
                }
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
            None => view.context_id = None,
            Some(None) => {}
            Some(Some(ContextAction::CopySelection)) => {
                if let Some(sel) = view.selection.filter(|s| !s.is_empty()) {
                    let fs = ui.font_system();
                    let text = selection_text(
                        sel,
                        &mut view.cache,
                        &mut view.widths,
                        entries,
                        &key,
                        fs,
                        font,
                        line_count,
                    );
                    if !text.is_empty() {
                        ui.copy_text(text);
                    }
                }
            }
            // 动作触发帧才按 id 取出所需字段（菜单悬停帧零拷贝）
            Some(Some(ContextAction::Fill)) => {
                if let Some((topic, payload)) =
                    entry_by_id(entries, id).map(|e| (e.topic.clone(), e.payload.clone()))
                {
                    state.draft = Some(DraftFill {
                        topic: Some(topic),
                        payload,
                    });
                }
            }
            Some(Some(ContextAction::Resend)) => {
                if let Some((topic, payload)) =
                    entry_by_id(entries, id).map(|e| (e.topic.clone(), e.payload.clone()))
                {
                    if let Some(notice) = do_publish(state, mqtt, &topic, &payload) {
                        view.pending_notice = Some(notice);
                    }
                }
            }
            Some(Some(ContextAction::Blacklist)) => {
                if let Some(topic) = entry_by_id(entries, id).map(|e| e.topic.clone()) {
                    if crate::blacklist::add(&mut state.topic_blacklist, &topic) {
                        log::info!("加入主题黑名单: {topic}");
                        crate::widgets::dialogs::save_subscribe_config(state);
                    }
                }
            }
        }
    }
    // 放回 cache_key（与函数开头的 take 配对）
    view.cache_key = Some(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, sent: bool, payload: &str) -> MsgEntry {
        MsgEntry {
            id,
            time: test_time(),
            topic: "smoke/log".to_string(),
            payload: payload.to_string(),
            sent,
        }
    }

    /// 与旧固定时间字符串 "2026-12-04 12:00:00" 等值的 DateTime
    fn test_time() -> crate::time_util::DateTime {
        crate::time_util::DateTime {
            year: 2026,
            month: 12,
            day: 4,
            hour: 12,
            minute: 0,
            second: 0,
            millis: 0,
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

    /// 大小写折叠后总字节数恰好抵消（'İ' 2→3 字节 + 'Å' 3→2 字节）时，lower 的
    /// 命中偏移会落在原文字符中间（切片会 panic）：应退化为大小写敏感查找。
    #[test]
    fn find_ranges_offset_shift_does_not_panic() {
        let text = "\u{0130}\u{212b}x"; // "İÅx"
        let q = "\u{e5}"; // "å"
        assert_eq!(text.len(), text.to_lowercase().len());
        assert!(find_ranges_with(text, q, &q.to_lowercase(), None).is_empty());
        // 退化后仍能按原文大小写敏感命中真实存在的词
        let hit = find_ranges_with(
            text,
            "\u{212b}",
            &"\u{212b}".to_lowercase(),
            None,
        );
        assert_eq!(hit, vec![(2, 5)]);
    }

    /// 输入框保留原样输入（可键入空格）；比较/过滤只认 trim 后的查询词。
    #[test]
    fn cache_key_trims_query_but_view_keeps_typed_spaces() {
        let mut view = MessageLogView::new();
        view.query = "  hello world  ".to_string();
        let key = CacheKey::from_view(&view, 600.0);
        assert_eq!(key.query, "hello world");
        assert_eq!(key.query_lower, "hello world");
        assert!(key.matches_view(&view, 600.0));
        // 尾部空格变化不触发重建（输入中不抖动）
        view.query = "hello world ".to_string();
        assert!(key.matches_view(&view, 600.0));
        view.query = "hello worl".to_string();
        assert!(!key.matches_view(&view, 600.0));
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
        assert!(passes(DirFilter::All, true, "", "", &recv));
        assert!(passes(DirFilter::Received, true, "", "", &recv));
        assert!(!passes(DirFilter::Sent, true, "", "", &recv));
        assert!(passes(DirFilter::Sent, true, "", "", &sent));
        // 筛选模式：查询命中 payload 或 topic（大小写不敏感，与高亮模式同口径）
        assert!(passes(DirFilter::All, true, "hello", "hello", &recv));
        assert!(passes(DirFilter::All, true, "HELLO", "hello", &recv));
        assert!(passes(DirFilter::All, true, "SMOKE", "smoke", &recv));
        assert!(!passes(DirFilter::All, true, "nope", "nope", &recv));
        // 高亮模式：不过滤
        assert!(passes(DirFilter::All, false, "nope", "nope", &recv));
    }

    /// 整块消息拆成的行：头部行、payload 行、分隔线行，各行文本不得重复。
    #[test]
    fn message_block_splits_into_header_payload_and_separator() {
        use cpui::{Font, FontSet, FontSystem};
        let fs = FontSystem::new(&FontSet::default()).expect("字体系统");
        let font = Font::mono(12.0);
        let e = entry(1, false, "{\"temp\":22.0}");
        let payload_text = e.payload.clone();
        let (block, payload_offset) = format_block(&e.time.timestamp(), "←", &e.topic, &payload_text);
        let spans = message_spans(&e, &payload_text, payload_offset, "", "");
        let mut widths = std::collections::HashMap::new();
        let mut cw = CharWidths::new(&fs, font, &mut widths);
        let lines = build_lines(&block, &spans, &mut cw, 600.0);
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
        let (block, offset) = format_block(&e.time.timestamp(), "→", &e.topic, &e.payload);
        let spans = message_spans(&e, &e.payload, offset, "b", "b");
        // 时间段
        assert_eq!(spans[0].0, 0);
        assert_eq!(spans[0].2, SegStyle::Muted);
        // 方向段
        assert!(spans.iter().any(|s| s.2 == SegStyle::Dir(true)));
        // 命中段
        assert!(spans.iter().any(|s| s.2 == SegStyle::Match));
        // 分隔线
        assert!(spans.iter().any(|s| s.2 == SegStyle::Dim));
        assert_eq!(block.len(), block_len(offset, &e.payload));
        // 分隔线段必须落在 UTF-8 边界上，且覆盖到块尾
        let dim = spans.iter().find(|s| s.2 == SegStyle::Dim).unwrap();
        assert_eq!(dim.1, block.len());
        assert!(block.is_char_boundary(dim.0) && block.is_char_boundary(dim.1));
    }

    #[test]
    fn entry_id_at_line_skips_filtered_entries() {
        let mut cache = LogCache::new();
        cache.push_metric(10, 0, 0);
        cache.push_metric(11, 3, 0);
        cache.push_metric(12, 2, 0);
        assert_eq!(cache.entry_id_at_line(0), Some(11));
        assert_eq!(cache.entry_id_at_line(2), Some(11));
        assert_eq!(cache.entry_id_at_line(3), Some(12));
        assert_eq!(cache.entry_id_at_line(4), Some(12));
        assert_eq!(cache.entry_id_at_line(5), None);
        assert_eq!(cache.visible, 2);
        // 头部裁剪后 base 前移，二分仍能定位
        cache.pop_front_metric(); // 移除 10（0 行）
        cache.pop_front_metric(); // 移除 11（3 行）
        assert_eq!(cache.entry_id_at_line(0), Some(12));
        assert_eq!(cache.entry_id_at_line(2), None);
        assert_eq!(cache.total_lines, 2);
        assert_eq!(cache.visible, 1);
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

    #[test]
    fn text_selection_range_in_row_clamps_and_orders() {
        // 反向拖选（anchor 在后、cursor 在前）应按文档顺序归一
        let sel = TextSelection {
            anchor: TextPos { row: 2, byte: 4 },
            cursor: TextPos { row: 0, byte: 2 },
        };
        assert_eq!(sel.ordered().0, TextPos { row: 0, byte: 2 });
        assert_eq!(sel.ordered().1, TextPos { row: 2, byte: 4 });
        assert!(!sel.is_empty());
        // 首行：从 2 到行尾；中间行：整行；末行：0..4；范围外 None
        assert_eq!(sel.range_in_row(0, 10), Some((2, 10)));
        assert_eq!(sel.range_in_row(1, 7), Some((0, 7)));
        assert_eq!(sel.range_in_row(2, 10), Some((0, 4)));
        assert_eq!(sel.range_in_row(3, 10), None);
        // 字节偏移超过行长度时钳制
        let over = TextSelection {
            anchor: TextPos { row: 0, byte: 0 },
            cursor: TextPos { row: 0, byte: usize::MAX },
        };
        assert_eq!(over.range_in_row(0, 5), Some((0, 5)));
        // 空选区不选中任何东西
        let empty = TextSelection {
            anchor: TextPos { row: 1, byte: 3 },
            cursor: TextPos { row: 1, byte: 3 },
        };
        assert!(empty.is_empty());
        assert_eq!(empty.range_in_row(1, 10), None);
    }

    #[test]
    fn line_runs_split_at_selection_boundaries() {
        let line = LogLine {
            text: "abcXYZdef".to_string(),
            segs: vec![
                (0, 3, SegStyle::Muted),
                (3, 6, SegStyle::Match),
                (6, 9, SegStyle::Normal),
            ],
            soft_wrap: false,
        };
        // 选区跨过样式边界 2..8：输出区间连续、覆盖整行，且每段要么全选要么全不选
        let runs = line_runs(&line, Some((2, 8)));
        assert_eq!(runs.first().unwrap().0, 0);
        assert_eq!(runs.last().unwrap().1, 9);
        for w in runs.windows(2) {
            assert_eq!(w[0].1, w[1].0, "区间必须连续无空隙");
        }
        for &(a, b, _, selected) in &runs {
            assert_eq!(selected, a >= 2 && b <= 8, "选区标记错: {a}..{b}");
            if selected {
                assert!(a >= 2 && b <= 8);
            }
        }
        // 选区外的命中高亮段仍是 Match，选区内保留 Match 但叠选区底色
        assert!(runs
            .iter()
            .any(|&(a, b, st, sel)| a == 3 && b == 6 && st == SegStyle::Match && sel));
        // 无选区：区间只按样式切分
        let runs = line_runs(&line, None);
        assert_eq!(
            runs.iter().map(|&(a, b, st, sel)| (a, b, st, sel)).collect::<Vec<_>>(),
            vec![
                (0, 3, SegStyle::Muted, false),
                (3, 6, SegStyle::Match, false),
                (6, 9, SegStyle::Normal, false),
            ]
        );
        // 空行不产生区间
        let empty = LogLine {
            text: String::new(),
            segs: Vec::new(),
            soft_wrap: false,
        };
        assert!(line_runs(&empty, Some((0, 5))).is_empty());
    }

    #[test]
    fn word_range_at_picks_word_under_byte() {
        let text = "cmd:sysinfo ok";
        assert_eq!(word_range_at(text, 0), (0, 3));
        assert_eq!(word_range_at(text, 4), (4, 11));
        assert_eq!(word_range_at(text, 12), (12, 14));
        // 标点按连续标点成词
        assert_eq!(word_range_at(text, 3), (3, 4));
        // 中文按连续 CJK 成词
        assert_eq!(word_range_at("响应结果:成功", 0), (0, 12));
        assert_eq!(word_range_at("响应结果:成功", 13), (13, 19));
        // 越界字节钳制到行尾
        assert_eq!(word_range_at(text, 999), (12, 14));
        // 空串
        assert_eq!(word_range_at("", 5), (0, 0));
    }

    #[test]
    fn selection_text_joins_rows_and_soft_wraps() {
        use cpui::{Font, FontSet, FontSystem};
        let fs = FontSystem::new(&FontSet::default()).expect("字体系统");
        let font = Font::mono(12.0);
        let mut widths = std::collections::HashMap::new();
        // 两条消息：第一条 payload 会软换行，第二条是单行
        let long = "x".repeat(200);
        let mut entries = std::collections::VecDeque::new();
        entries.push_back(entry(1, false, &long));
        entries.push_back(entry(2, true, "hi"));
        let key = CacheKey {
            query: String::new(),
            query_lower: String::new(),
            dir: DirFilter::All,
            filter_mode: true,
            font_size: 12.0,
            json_fmt: false,
            wrap_width: 300.0,
        };
        let mut cache = LogCache::new();
        let mut lines = Vec::new();
        for e in &entries {
            let ls = message_lines(e, &e.payload, "", "", &fs, font, key.wrap_width, &mut widths);
            lines.push(ls.len());
            cache.push_metric(e.id, ls.len(), 0);
        }
        assert!(lines[0] > 3, "长 payload 应软换行为多行");
        // 选第一条消息的整段：软换行续行之间不补换行，行尾直接拼接
        let sel = TextSelection {
            anchor: TextPos { row: 0, byte: 0 },
            cursor: TextPos {
                row: lines[0] - 1,
                byte: usize::MAX,
            },
        };
        let total = cache.total_lines;
        let text = selection_text(
            sel,
            &mut cache,
            &mut widths,
            &entries,
            &key,
            &fs,
            font,
            total,
        );
        assert!(text.contains("smoke/log"), "应包含头部主题");
        assert!(text.contains(&long), "软换行拼回应还原完整 payload");
        assert!(!text.contains("hi"), "不应跨到第二条消息");
        // 选两行头部 + payload 开头（跨物理行）：物理行之间补 \n
        let sel = TextSelection {
            anchor: TextPos { row: 0, byte: 0 },
            cursor: TextPos { row: 1, byte: 2 },
        };
        let text = selection_text(
            sel,
            &mut cache,
            &mut widths,
            &entries,
            &key,
            &fs,
            font,
            total,
        );
        assert!(text.starts_with("[2026-12-04 12:00:00] ← smoke/log\nxx"), "物理行间应有换行: {text:?}");
        // 空选区返回空串
        let empty = TextSelection {
            anchor: TextPos { row: 0, byte: 3 },
            cursor: TextPos { row: 0, byte: 3 },
        };
        assert!(selection_text(
            empty,
            &mut cache,
            &mut widths,
            &entries,
            &key,
            &fs,
            font,
            total
        )
        .is_empty());
    }

    /// 无头交互测试载体：把 `message_log::render` 当成一个 App 跑。
    struct LogApp {
        view: MessageLogView,
        state: AppState,
        mqtt: MqttHandle,
        _req_rx: async_channel::Receiver<crate::bridge::MqttRequest>,
    }

    impl cpui::App for LogApp {
        fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
            super::render(&mut self.view, &mut self.state, &mut self.mqtt, ui);
        }
    }

    struct LogDriver {
        r: cpui::Offscreen,
        ctx: cpui::Context,
        app: LogApp,
        start: std::time::Instant,
        ms: u64,
    }

    impl LogDriver {
        fn new(payload: &str) -> LogDriver {
            let (tx, rx) = async_channel::unbounded();
            let mut state = AppState::new_for_test();
            state.push_entry("smoke/log".to_string(), payload.to_string(), false);
            state.push_entry("smoke/log".to_string(), "second".to_string(), true);
            let app = LogApp {
                view: MessageLogView::new(),
                state,
                mqtt: MqttHandle::new(tx),
                _req_rx: rx,
            };
            let mut d = LogDriver {
                r: cpui::Offscreen::new(800.0, 400.0, 1.0).unwrap(),
                ctx: cpui::Context::new(cpui::Theme::dark()),
                app,
                start: std::time::Instant::now(),
                ms: 0,
            };
            d.frame();
            d.frame();
            d
        }

        fn frame(&mut self) -> cpui::FrameOutput {
            self.ms += 16;
            self.ctx.input.time = Some(self.start + std::time::Duration::from_millis(self.ms));
            self.ctx.frame(&mut self.r, &mut self.app)
        }

        fn rect(&self) -> cpui::Rect {
            self.app.view.last_list_rect.expect("日志列表已布局")
        }

        /// 显示行 `row` 的中心 y（无滚动时）
        fn row_y(&self, row: usize) -> f32 {
            let rect = self.rect();
            rect.y + (row as f32 + 0.5) * (self.app.view.font_size * 1.45).max(14.0)
        }

        fn press(&mut self, at: (f32, f32)) -> cpui::FrameOutput {
            self.ctx.input.pointer = Some(at);
            self.ctx.input.pressed = true;
            self.ctx.input.down = true;
            self.frame()
        }

        fn release(&mut self) -> cpui::FrameOutput {
            self.ctx.input.released = true;
            self.ctx.input.down = false;
            self.frame()
        }

        fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
            self.press(from);
            self.ctx.input.pointer = Some(to);
            self.frame();
            self.release();
        }

        fn copy_key(&mut self) -> Option<String> {
            self.ctx.input.push_key(cpui::Key::Copy);
            self.frame().clipboard
        }
    }

    #[test]
    fn drag_select_then_ctrl_c_copies_selected_text() {
        let mut d = LogDriver::new("hello world foo");
        let rect = d.rect();
        let left = rect.x + 8.0;
        let before = d.r.snapshot().pixels.clone();
        // 第 1 行是 payload；从行首拖到行尾以外（index_at 会钳制到行尾）
        d.drag((left + 1.0, d.row_y(1)), (left + 500.0, d.row_y(1)));
        // 选区底色应真的画到画面上（与拖选前相比有可观的像素变化）
        let after = d.r.snapshot();
        let changed = before
            .iter()
            .zip(after.pixels.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed >= 100, "拖选后应画出选区底色，变化像素仅 {changed}");
        let copied = d.copy_key().expect("Ctrl+C 应写入剪贴板");
        assert_eq!(copied, "hello world foo");
    }

    #[test]
    fn drag_select_across_rows_keeps_physical_newline() {
        let mut d = LogDriver::new("hello");
        let rect = d.rect();
        let left = rect.x + 8.0;
        // 从头部行行首拖到 payload 行第 2 个字符
        d.drag((left + 1.0, d.row_y(0)), (left + 10.0, d.row_y(1)));
        let copied = d.copy_key().expect("Ctrl+C 应写入剪贴板");
        assert!(
            copied.starts_with('[') && copied.contains("] ← smoke/log\n"),
            "跨物理行应保留换行: {copied:?}"
        );
        assert!(copied.ends_with("he") || copied.ends_with('h'), "应选到第二行开头: {copied:?}");
    }

    #[test]
    fn double_click_selects_word_and_triple_click_selects_row() {
        let mut d = LogDriver::new("hello world foo");
        let rect = d.rect();
        let left = rect.x + 8.0;
        let at = (left + 2.0, d.row_y(1));
        // 双击选词
        d.press(at);
        d.release();
        d.press(at);
        d.release();
        let copied = d.copy_key().expect("双击后 Ctrl+C 应复制单词");
        assert_eq!(copied, "hello");
        // 三击选整行（连续点击间隔 16ms 内，仍在双击时间窗内）
        d.press(at);
        d.release();
        let copied = d.copy_key().expect("三击后 Ctrl+C 应复制整行");
        assert_eq!(copied, "hello world foo");
    }

    #[test]
    fn ctrl_a_selects_all_and_ctrl_c_copies_it() {
        let mut d = LogDriver::new("abc");
        d.ctx.input.push_key(cpui::Key::SelectAll);
        d.frame();
        let copied = d.copy_key().expect("Ctrl+A 后 Ctrl+C 应写入剪贴板");
        assert!(copied.contains("← smoke/log"));
        assert!(copied.contains("abc"));
        assert!(copied.contains("second"));
        // 第一条消息末尾的物理行是分隔线，两条消息之间应换行
        assert!(copied.contains("\n"));
    }

    /// 消息历史框自动滑动：新消息到达后滚到末尾，最新一条始终可见。
    #[test]
    fn stays_at_the_newest_message_as_entries_arrive() {
        let mut d = LogDriver::new("hello");
        // 400px 视口约 20 行，每条消息 3 行，40 条必定溢出
        for i in 0..40 {
            d.app
                .state
                .push_entry("smoke/log".to_string(), format!("m{i}"), false);
        }
        d.frame();
        d.frame();
        assert_eq!(d.app.view.last_at_end, Some(true), "灌满后应停在末尾");
        // 继续来新消息：每一帧后都应仍贴底（不残留旧滚动位置）
        for i in 0..5 {
            d.app
                .state
                .push_entry("smoke/log".to_string(), format!("n{i}"), false);
            d.frame();
            d.frame();
            assert_eq!(
                d.app.view.last_at_end,
                Some(true),
                "第 {i} 条新消息后应仍贴在末尾"
            );
        }
        // 用户上滚看历史：静止时停在原处
        let rect = d.rect();
        d.ctx.input.pointer = Some((rect.x + 20.0, rect.y + 20.0));
        d.ctx.input.scroll = -240.0;
        d.frame();
        d.frame();
        d.ctx.input.scroll = 0.0;
        assert_eq!(d.app.view.last_at_end, Some(false), "上滚后应离开末尾");
        // 但新消息一到，必须自动滑回最新一条
        d.app
            .state
            .push_entry("smoke/log".to_string(), "after-scroll".to_string(), false);
        d.frame();
        d.frame();
        assert_eq!(
            d.app.view.last_at_end,
            Some(true),
            "上滚状态下新消息到达也应滑到最新"
        );
    }
}