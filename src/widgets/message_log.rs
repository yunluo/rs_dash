use crate::state::{AppState, ConnState};
use crate::theme;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum DirFilter {
    All,
    Received,
    Sent,
}

pub struct MessageLogView {
    state: gpui::Entity<AppState>,
    search: gpui::Entity<InputState>,
    dir: DirFilter,
    /// 筛选模式（true=隐藏不匹配；false=高亮+导航）
    filter_mode: bool,
    /// 高亮模式下的当前匹配序号（对全部匹配计数）
    nav_index: usize,
    autoscroll: bool,
    json_fmt: bool,
    font_size: f32,
    list: ListState,
    /// 可见集合签名，变化时 reset 列表状态
    last_sig: Option<u64>,
    /// 滚动条几何（render 每帧算好，供窗口级 mousemove 拖拽用；None=无需滚动）
    scrollbar_geom: Rc<Cell<Option<ScrollbarGeom>>>,
    /// 滚动条轨道 bounds（canvas paint 捕获，窗口坐标）
    scrollbar_track: Rc<Cell<Bounds<Pixels>>>,
    /// 拖拽抓取偏移（按下时鼠标在拇指内的 y）
    thumb_grab: Rc<Cell<Pixels>>,
    /// 上次换算出的滚动偏移（相同则跳过 set+refresh，避免抖动触发的无谓帧）
    last_thumb_top: Rc<Cell<Option<Pixels>>>,
}

/// 滚动条几何快照：轨道高/拇指高/拇指 y/最大滚动偏移
#[derive(Clone, Copy)]
struct ScrollbarGeom {
    track_h: Pixels,
    thumb_h: Pixels,
    thumb_y: Pixels,
    max: Pixels,
}

/// 滚动条配色（主题色快照，打包避免参数过多）
#[derive(Clone, Copy)]
struct ScrollbarColors {
    track: Hsla,
    thumb: Hsla,
    thumb_hover: Hsla,
}

impl MessageLogView {
    pub fn new(state: gpui::Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("筛选 Payload…")
                .clean_on_escape()
        });

        let list = ListState::new(0, ListAlignment::Top, px(300.));
        // 滚动即刷新窗口：滚动条是外部绘制的覆盖层，位置取自列表的实时偏移
        list.set_scroll_handler(|_, window, _| window.refresh());

        // 注册为 Ctrl+F 的聚焦目标
        cx.set_global(crate::SearchTarget(Some(search.clone())));
        // 注册为 Home/End/PgUp/PgDn 全局快捷键的路由目标
        cx.set_global(crate::LogTarget(Some(cx.entity())));

        // 搜索词变化：重置高亮导航
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.nav_index = 0;
                cx.notify();
            }
        })
        .detach();

        // 日志/过滤状态变化触发重绘
        cx.observe(&state, |_, _, cx| cx.notify()).detach();

        Self {
            state,
            search,
            dir: DirFilter::All,
            filter_mode: true,
            nav_index: 0,
            autoscroll: true,
            json_fmt: true,
            font_size: 12.,
            list,
            last_sig: None,
            scrollbar_geom: Rc::new(Cell::new(None)),
            scrollbar_track: Rc::new(Cell::new(Bounds::default())),
            thumb_grab: Rc::new(Cell::new(px(0.))),
            last_thumb_top: Rc::new(Cell::new(None)),
        }
    }

    /// Home：滚到顶部。向上离开底部即脱离自动跟随（否则下一条消息立刻
    /// 把视图拽回底，翻历史形同虚设）；勾选框随 render 同步显示
    pub fn scroll_log_home(&mut self, cx: &mut Context<Self>) {
        self.autoscroll = false;
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// End：滚到底并恢复自动滚动（跳到最新即视为想跟随新消息）
    pub fn scroll_log_end(&mut self, cx: &mut Context<Self>) {
        self.autoscroll = true;
        self.list.scroll_to_end();
        cx.notify();
    }

    /// PageUp/PageDown：翻一屏（视口高度来自上一帧布局）。
    /// 向上翻页脱离自动跟随（同 Home 的理由）；向下翻不强行重挂跟随，
    /// 只有 End 才表示「跳到最新」
    pub fn scroll_log_page(&mut self, up: bool, cx: &mut Context<Self>) {
        if up {
            self.autoscroll = false;
        }
        let h = self.list.viewport_bounds().size.height;
        if h > px(0.) {
            if up {
                self.list.scroll_by(-h);
            } else {
                self.list.scroll_by(h);
            }
        }
        cx.notify();
    }

    fn filter_btn(
        &self,
        id: &'static str,
        label: &'static str,
        d: DirFilter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.dir == d;
        let view = cx.entity();
        Button::new(id)
            .label(label)
            .xsmall()
            .when(active, |b| b.primary())
            .when(!active, |b| b.ghost())
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.dir = d;
                    this.nav_index = 0;
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

/// 滚动条覆盖层：细轨道 + 拇指，点击轨道跳转、拖拽拇指平滑滚动。
/// 走 ListState 的 scrollbar_* 支撑 API；move/up 用窗口级监听（canvas paint
/// 阶段注册、每帧重注册），拖拽移出轨道不丢事件。无滚动空间时不渲染。
fn scrollbar_element(
    list: &ListState,
    geom: &Rc<Cell<Option<ScrollbarGeom>>>,
    track_bounds: &Rc<Cell<Bounds<Pixels>>>,
    thumb_grab: &Rc<Cell<Pixels>>,
    last_thumb_top: &Rc<Cell<Option<Pixels>>>,
    colors: ScrollbarColors,
) -> Option<AnyElement> {
    let g = geom.get()?;
    Some(
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(10.))
            .cursor_pointer()
            // 越界绘制兜底：拇指 y 计算异常时也不允许溢出轨道
            .overflow_hidden()
            .hover(move |s| s.bg(colors.track))
            .on_mouse_down(MouseButton::Left, {
                let list = list.clone();
                let geom = geom.clone();
                let track_bounds = track_bounds.clone();
                let thumb_grab = thumb_grab.clone();
                let last_thumb_top = last_thumb_top.clone();
                move |ev: &MouseDownEvent, window, cx| {
                    let Some(g) = geom.get() else { return };
                    let rel = ev.position.y - track_bounds.get().origin.y;
                    // 点在拇指上 → 记录抓取偏移原位拖；点在轨道 → 拇指居中跳转
                    let grab = if rel >= g.thumb_y && rel <= g.thumb_y + g.thumb_h {
                        rel - g.thumb_y
                    } else {
                        g.thumb_h / 2.
                    };
                    thumb_grab.set(grab);
                    list.scrollbar_drag_started();
                    let travel = (g.track_h - g.thumb_h).max(px(1.));
                    let top = ((rel - grab) / travel * g.max).max(px(0.)).min(g.max);
                    last_thumb_top.set(Some(top));
                    list.set_offset_from_scrollbar(point(px(0.), -top));
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .child(
                div()
                    .absolute()
                    .top(g.thumb_y)
                    .right(px(2.))
                    .w(px(6.))
                    .h(g.thumb_h)
                    .bg(colors.thumb)
                    .hover(move |s| s.bg(colors.thumb_hover)),
            )
            // 透明画布仅用于在 paint 阶段捕获轨道 bounds 并注册窗口级拖拽监听
            .child(
                canvas(
                    |_, _, _| {},
                    {
                        let list = list.clone();
                        let geom = geom.clone();
                        let track_bounds = track_bounds.clone();
                        let thumb_grab = thumb_grab.clone();
                        let last_thumb_top = last_thumb_top.clone();
                        move |bounds, _, window, _| {
                            track_bounds.set(bounds);
                            window.on_mouse_event({
                                let list = list.clone();
                                let geom = geom.clone();
                                let track_bounds = track_bounds.clone();
                                let thumb_grab = thumb_grab.clone();
                                let last_thumb_top = last_thumb_top.clone();
                                move |ev: &MouseMoveEvent, phase, window, _| {
                                    if !phase.bubble()
                                        || ev.pressed_button != Some(MouseButton::Left)
                                    {
                                        return;
                                    }
                                    if !list.is_scrollbar_dragging() {
                                        return;
                                    }
                                    let Some(g) = geom.get() else { return };
                                    let rel = ev.position.y - track_bounds.get().origin.y;
                                    let travel = (g.track_h - g.thumb_h).max(px(1.));
                                    let top =
                                        ((rel - thumb_grab.get()) / travel * g.max)
                                            .max(px(0.))
                                            .min(g.max);
                                    // 亚像素抖动换算出的偏移相同则不动、不重绘
                                    if last_thumb_top.get() == Some(top) {
                                        return;
                                    }
                                    last_thumb_top.set(Some(top));
                                    list.set_offset_from_scrollbar(point(px(0.), -top));
                                    window.refresh();
                                }
                            });
                            window.on_mouse_event({
                                let list = list.clone();
                                move |ev: &MouseUpEvent, phase, window, _| {
                                    if !phase.bubble() || ev.button != MouseButton::Left {
                                        return;
                                    }
                                    if !list.is_scrollbar_dragging() {
                                        return;
                                    }
                                    list.scrollbar_drag_ended();
                                    window.refresh();
                                }
                            });
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element(),
    )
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

fn entry_signature(
    dir: DirFilter,
    filter_mode: bool,
    query: &str,
    total: usize,
    first_id: Option<u64>,
    last_id: Option<u64>,
) -> u64 {
    let mut h = DefaultHasher::new();
    (dir as u8).hash(&mut h);
    filter_mode.hash(&mut h);
    query.hash(&mut h);
    total.hash(&mut h);
    first_id.hash(&mut h);
    last_id.hash(&mut h);
    h.finish()
}

fn pretty_json(payload: &str) -> String {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| payload.to_string())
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

impl Render for MessageLogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 只在该块内持有 AppState 读借用，结束后再可变借用 cx 注册回调
        struct Prepared {
            total: usize,
            visible: Rc<Vec<usize>>,
            starts: Rc<Vec<usize>>,
            counts: Rc<Vec<usize>>,
            current_match: Option<usize>,
            count_text: String,
            hl_query: Option<Rc<str>>,
        }
        let prep = {
            let s = self.state.read(cx);
            let query = self.search.read(cx).value().trim().to_string();
            let ql = query.to_lowercase();

            let visible: Vec<usize> = s
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| match self.dir {
                    DirFilter::All => true,
                    DirFilter::Received => !e.sent,
                    DirFilter::Sent => e.sent,
                })
                .filter(|(_, e)| {
                    if self.filter_mode && !ql.is_empty() {
                        e.payload.to_lowercase().contains(&ql)
                    } else {
                        true
                    }
                })
                .map(|(i, _)| i)
                .collect();

            let total = s.entries.len();
            let first_id = s.entries.front().map(|e| e.id);
            let last_id = s.entries.back().map(|e| e.id);
            let sig = entry_signature(
                self.dir,
                self.filter_mode,
                &query,
                total,
                first_id,
                last_id,
            );

            // 列表项集合变化时重置；关闭自动滚动时保留原逻辑位置；
            // 拖拽滚动条期间不跳底，否则拖动会被新消息打断。
            // ⚠️ reset() 会清掉 ListState 内部的拖拽标志，必须先捕获、reset 后
            // 重新置位（以 reset 时刻的内容高度重新冻结），否则拖拽静默中断
            if self.last_sig != Some(sig) {
                let was_dragging = self.list.is_scrollbar_dragging();
                let top = self.list.logical_scroll_top();
                self.list.reset(visible.len());
                if was_dragging {
                    self.list.scrollbar_drag_started();
                }
                if self.autoscroll && !was_dragging {
                    self.list.scroll_to_end();
                } else {
                    self.list.scroll_to(top);
                }
                self.last_sig = Some(sig);
            }

            // 计数/起点（高亮模式用）
            // 必须与渲染同一份文本：json_fmt 开启时按 pretty 后的文本计数，
            // 否则「x/y 个匹配」与画面高亮块数错位（渲染在下方同样做 pretty）
            let counts: Rc<Vec<usize>>;
            let starts: Rc<Vec<usize>>;
            let mut total_matches = 0usize;
            if !self.filter_mode && !ql.is_empty() {
                let mut c = Vec::with_capacity(visible.len());
                let mut st = Vec::with_capacity(visible.len());
                for &ei in &visible {
                    st.push(total_matches);
                    let source = if self.json_fmt {
                        pretty_json(&s.entries[ei].payload)
                    } else {
                        s.entries[ei].payload.clone()
                    };
                    let n = find_ranges(&source, &ql).len();
                    c.push(n);
                    total_matches += n;
                }
                counts = Rc::new(c);
                starts = Rc::new(st);
            } else {
                counts = Rc::new(vec![0usize; visible.len()]);
                starts = Rc::new(vec![0usize; visible.len()]);
            }

            let current_match = if total_matches > 0 {
                Some(self.nav_index % total_matches)
            } else {
                None
            };
            let visible_count = visible.len();
            let count_text = if ql.is_empty() {
                String::new()
            } else if self.filter_mode {
                format!("筛选: {visible_count} 条")
            } else {
                let cur = current_match.map(|c| c + 1).unwrap_or(0);
                format!("{cur}/{total_matches} 个匹配")
            };

            // 存到局部结构以便列表闭包重用
            Prepared {
                total,
                visible: Rc::new(visible),
                starts,
                counts,
                current_match,
                count_text,
                hl_query: if !self.filter_mode && !ql.is_empty() {
                    Some(Rc::from(ql.as_str()))
                } else {
                    None
                },
            }
        };

        let visible_count = prep.visible.len();
        let view = cx.entity();
        let filter_mode = self.filter_mode;
        let autoscroll = self.autoscroll;
        let json_fmt = self.json_fmt;
        let font = self.font_size;
        let nav_current = prep.current_match;
        let state_for_list = self.state.clone();
        let starts = prep.starts.clone();
        let counts = prep.counts.clone();
        let hl_query = prep.hl_query.clone();
        let visible = prep.visible.clone();
        let count_text = prep.count_text.clone();
        let total = prep.total;
        // 空态：不是空白，而是下一步的指引
        let empty_hint = if total == 0 {
            Some(match self.state.read(cx).conn {
                ConnState::Disconnected => {
                    "未连接 Broker —— 菜单「连接 → MQTT 连接」后，收发的消息会显示在这里"
                }
                _ => "等待消息…（已自动发送主题发现探测）",
            })
        } else {
            None
        };
        let hl_bg = rgb(theme::highlight_bg());
        let hl_active = rgb(theme::highlight_active_bg());
        let hl_fg = rgb(theme::highlight_fg());
        let sent_color = rgb(theme::dir_sent());
        let recv_color = rgb(theme::dir_recv());
        let muted = cx.theme().muted_foreground;
        let dim = cx.theme().colors.border;
        let fg = cx.theme().foreground;
        // 滚动条几何：基于上一帧布局数据（首帧视口为 0 / 内容不足一屏则不显示）
        let viewport_h = self.list.viewport_bounds().size.height;
        let max = self.list.max_offset_for_scrollbar().y;
        let offset = -self.list.scroll_px_offset_for_scrollbar().y;
        let scrollbar = if viewport_h > px(0.) && max > px(0.) {
            let thumb_h = (viewport_h * (viewport_h / (viewport_h + max)))
                .max(px(24.))
                .min(viewport_h);
            let travel = viewport_h - thumb_h;
            // scroll_to_end 的 anchor 会取到整份内容高度（> max），必须 clamp
            // 到轨道行程内，否则拇指溢出轨道画到下方发布栏区域
            let thumb_y = (travel * (offset / max)).max(px(0.)).min(travel);
            self.scrollbar_geom.set(Some(ScrollbarGeom {
                track_h: viewport_h,
                thumb_h,
                thumb_y,
                max,
            }));
            scrollbar_element(
                &self.list,
                &self.scrollbar_geom,
                &self.scrollbar_track,
                &self.thumb_grab,
                &self.last_thumb_top,
                ScrollbarColors {
                    track: cx.theme().colors.scrollbar,
                    thumb: cx.theme().colors.scrollbar_thumb,
                    thumb_hover: cx.theme().colors.scrollbar_thumb_hover,
                },
            )
        } else {
            self.scrollbar_geom.set(None);
            None
        };
        let nav_view = cx.entity();

        v_flex()
            .size_full()
            .min_h_0()
            // 工具栏
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .child(self.filter_btn("f-all", "所有消息", DirFilter::All, cx))
                    .child(self.filter_btn("f-recv", "已接收", DirFilter::Received, cx))
                    .child(self.filter_btn("f-sent", "已发送", DirFilter::Sent, cx))
                    .child(
                        Input::new(&self.search)
                            .small()
                            .w(px(220.))
                            .prefix(Icon::new(IconName::Search).small()),
                    )
                    // 模式选择：选中项高亮为 primary，当前态一目了然
                    .child(
                        Button::new("mode-filter")
                            .ghost()
                            .xsmall()
                            .label("筛选")
                            .when(filter_mode, |b| b.primary())
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.filter_mode = true;
                                        this.nav_index = 0;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("mode-highlight")
                            .ghost()
                            .xsmall()
                            .label("高亮")
                            .when(!filter_mode, |b| b.primary())
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.filter_mode = false;
                                        this.nav_index = 0;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .when(!count_text.is_empty(), move |bar| {
                        bar.child(Label::new(count_text.clone())).when(
                            !filter_mode,
                            move |bar| {
                                bar.child(
                                    Button::new("nav-prev")
                                        .ghost()
                                        .xsmall()
                                        .label("▲")
                                        .on_click({
                                            let view = nav_view.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.nav_index =
                                                        this.nav_index.saturating_sub(1);
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("nav-next")
                                        .ghost()
                                        .xsmall()
                                        .label("▼")
                                        .on_click({
                                            let view = nav_view.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.nav_index =
                                                        this.nav_index.saturating_add(1);
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                            },
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Checkbox::new("autoscroll")
                            .label("自动滚动")
                            .checked(autoscroll)
                            .on_change({
                                let view = view.clone();
                                move |v, _, cx| {
                                    let on = *v;
                                    view.update(cx, |this, cx| {
                                        this.autoscroll = on;
                                        if on {
                                            this.list.scroll_to_end();
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Checkbox::new("json-fmt")
                            .label("JSON 格式化")
                            .checked(json_fmt)
                            .on_change({
                                let view = view.clone();
                                move |v, _, cx| {
                                    let on = *v;
                                    view.update(cx, |this, cx| {
                                        this.json_fmt = on;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("font-").ghost().xsmall().label("A-").on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.font_size = (this.font_size - 2.).max(8.);
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .child(Label::new(format!("{font:.0}")))
                    .child(
                        Button::new("font+").ghost().xsmall().label("A+").on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.font_size = (this.font_size + 2.).min(24.);
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .child(
                        Button::new("clear").ghost().xsmall().label("清空日志").on_click({
                            let state = self.state.clone();
                            let search = self.search.clone();
                            move |_, window, cx| {
                                state.update(cx, |s, cx| {
                                    s.entries.clear();
                                    s.next_id = 0;
                                    cx.notify();
                                });
                                search.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                            }
                        }),
                    ),
            )
            // 日志主体：变高虚拟列表（payload 可多行）+ 自绘滚动条覆盖层；
            // 空态显示指引而非空白
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .when_some(empty_hint, |d, hint| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .child(Label::new(hint).text_color(muted))
                    })
                    .when(empty_hint.is_none(), |d| {
                        d.child(
                            list(self.list.clone(), move |ix, _, cx| {
                        let s = state_for_list.read(cx);
                        let Some(&orig) = visible.get(ix) else {
                            return div().into_any_element();
                        };
                        let Some(e) = s.entries.get(orig) else {
                            return div().into_any_element();
                        };
                        let payload_text = if json_fmt {
                            pretty_json(&e.payload)
                        } else {
                            e.payload.clone()
                        };
                        let highlights_search = if let Some(ref q) = hl_query {
                            let start = starts.get(ix).copied().unwrap_or(0);
                            let count = counts.get(ix).copied().unwrap_or(0);
                            let active_local = nav_current.and_then(|c| {
                                if c >= start && c < start + count {
                                    Some(c - start)
                                } else {
                                    None
                                }
                            });
                            find_ranges(&payload_text, q)
                                .into_iter()
                                .enumerate()
                                .map(|(n, (a, b))| {
                                    let bg = if Some(n) == active_local {
                                        hl_active
                                    } else {
                                        hl_bg
                                    };
                                    (
                                        a..b,
                                        HighlightStyle {
                                            background_color: Some(bg.into()),
                                            color: Some(hl_fg.into()),
                                            ..Default::default()
                                        },
                                    )
                                })
                                .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        };
                        let arrow = if e.sent { "→" } else { "←" };
                        // 与 py 版一致：整条消息是一整块等宽纯文本；层次靠分段着色表达：
                        // 时间/topic 灰、箭头按方向着色（发=紫/收=绿）、payload 前景色、分隔线更淡。
                        let (block, payload_offset) =
                            format_block(&e.time, arrow, &e.topic, &payload_text);
                        let time_end = e.time.len() + 2; // "[time]" 全 ASCII
                        let arrow_start = time_end + 1;
                        let arrow_end = arrow_start + arrow.len();
                        let sep_start = payload_offset + payload_text.len() + 1; // payload 后的 '\n'
                        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = vec![
                            (
                                0..time_end,
                                HighlightStyle {
                                    color: Some(muted),
                                    ..Default::default()
                                },
                            ),
                            (
                                arrow_start..arrow_end,
                                HighlightStyle {
                                    color: Some(
                                        (if e.sent { sent_color } else { recv_color }).into(),
                                    ),
                                    ..Default::default()
                                },
                            ),
                            (
                                (arrow_end + 1)..payload_offset.saturating_sub(1),
                                HighlightStyle {
                                    color: Some(muted),
                                    ..Default::default()
                                },
                            ),
                            (
                                sep_start..block.len(),
                                HighlightStyle {
                                    color: Some(dim),
                                    ..Default::default()
                                },
                            ),
                        ];
                        let highlights = highlights
                            .drain(..)
                            .chain(highlights_search.into_iter().map(|(r, style)| {
                                ((r.start + payload_offset)..(r.end + payload_offset), style)
                            }))
                            .collect::<Vec<_>>();
                        div()
                            .w_full()
                            .px_2()
                            .py_1()
                            .font_family("Consolas")
                            .text_size(px(font))
                            .text_color(fg)
                            .child(StyledText::new(block).with_highlights(highlights))
                            .into_any_element()
                        })
                        .size_full()
                    )
                    })
                    .children(scrollbar),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(Label::new(format!("共 {total} 条")))
                    .child(Label::new(format!("显示 {visible_count} 条"))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{find_ranges, format_block, pretty_json, SEPARATOR_WIDTH};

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
    fn pretty_json_formatting() {
        assert_eq!(pretty_json("{\"a\":1}"), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_json("cmd:hello"), "cmd:hello");
    }

    #[test]
    fn format_block_matches_py_layout() {
        let (block, offset) =
            format_block("2026-12-04 12:00:00", "→", "smoke/log", "hi");
        let lines: Vec<&str> = block.lines().collect();
        // 头部行：与 py 版 "[时间] 方向 主题" 完全一致
        assert_eq!(lines[0], "[2026-12-04 12:00:00] → smoke/log");
        assert_eq!(lines[1], "hi");
        // 分隔线：50 个 ─
        assert_eq!(lines[2].chars().count(), SEPARATOR_WIDTH);
        assert!(lines[2].chars().all(|c| c == '─'));
        // payload 偏移可用于高亮定位
        assert_eq!(&block[offset..offset + 2], "hi");
    }

    #[test]
    fn format_block_offset_is_utf8_safe() {
        let (block, offset) = format_block("t", "←", "主题/中文", "响应结果");
        assert!(block.is_char_boundary(offset));
        assert_eq!(&block[offset..offset + "响应结果".len()], "响应结果");
    }
}
