//! 主题搜索对话框（二分 stub：UI 部分临时移除，定位 test 目标 recursion 爆点）
//!
//! 入口：状态栏「主题」菜单首项「搜索主题…」/ 工具菜单「搜索主题」（Ctrl+Shift+F）。

use crate::discovery::AgentInfo;
use crate::state::{AppState, DraftFill};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};

/// 单次渲染结果上限（对齐原版 _MAX_RESULTS）
const MAX_RESULTS: usize = 1000;

/// 一条可搜索条目：完整主题 + 厂别 + 相对群组显示名
#[derive(Clone, Debug)]
struct TopicEntry {
    topic: String,
    factory: String,
    group_label: String,
}

/// 群组显示路径相对化，规则与主题菜单一致：ha03/py_agent/ha03_l_cxj → ha03_l_cxj
fn relative_group_label(factory: &str, group: &str) -> String {
    let mut label = group.to_string();
    let prefix = format!("{factory}/");
    if let Some(rest) = label.strip_prefix(prefix.as_str()) {
        label = rest.to_string();
    }
    if let Some(rest) = label.strip_prefix("py_agent/") {
        label = rest.to_string();
    }
    label
}

/// 把发现树扁平化为可搜索条目（完整主题去重 + 按主题排序）
fn flatten_agent_map(tree: &BTreeMap<String, BTreeMap<String, Vec<AgentInfo>>>) -> Vec<TopicEntry> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for (factory, groups) in tree {
        for (group, devices) in groups {
            let group_label = relative_group_label(factory, group);
            for d in devices {
                if d.topic.is_empty() || !seen.insert(d.topic.clone()) {
                    continue;
                }
                entries.push(TopicEntry {
                    topic: d.topic.clone(),
                    factory: factory.clone(),
                    group_label: group_label.clone(),
                });
            }
        }
    }
    entries.sort_by(|a, b| a.topic.cmp(&b.topic));
    entries
}

/// 多关键字 AND 子串过滤（大小写不敏感；空 query 返回全部下标）
fn filter_topics(entries: &[TopicEntry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let tokens: Vec<&str> = query.split_whitespace().collect();
    entries
        .iter()
        .enumerate()
        // 小写化每条目只做一次，避免逐 token 重复分配
        .filter(|(_, e)| {
            let hay = e.topic.to_lowercase();
            tokens.iter().all(|t| hay.contains(t))
        })
        .map(|(i, _)| i)
        .collect()
}

/// 采纳判定：当前选中行对应的完整主题（空列表/越界 → None）。
/// 抽成纯函数便于单测覆盖采纳链路的核心决策。
fn select_topic(matched: &[TopicEntry], selected: usize) -> Option<&str> {
    matched.get(selected).map(|e| e.topic.as_str())
}

/// 结果列表视图：observe 搜索框，输入变化即重新过滤。
/// 打开时对发现树快照（与原版一致，不持有发现树引用）。
struct ResultsView {
    entries: Vec<TopicEntry>,
    search: gpui::Entity<InputState>,
    state: gpui::Entity<AppState>,
    list: ListState,
    selected: usize,
    matched: Vec<TopicEntry>,
    /// 上次渲染用的关键字：ListState::reset 会清滚动锚点（列表弹回顶部），
    /// 必须只在关键字真正变化时调用，否则列表每帧都无法滚动。
    last_query: Option<String>,
}

impl ResultsView {
    fn new(
        entries: Vec<TopicEntry>,
        search: gpui::Entity<InputState>,
        state: gpui::Entity<AppState>,
        list: ListState,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            entries,
            search,
            state,
            list,
            selected: 0,
            matched: Vec::new(),
            last_query: None,
        }
    }

    fn matched_count(&self) -> usize {
        self.matched.len()
    }

    fn selected_topic(&self) -> Option<&str> {
        select_topic(&self.matched, self.selected)
    }

    /// 采纳当前选中主题：复制到剪贴板 + 填充发布栏主题框 + 关闭对话框。
    /// 返回 false 表示无匹配（保持对话框打开，与原版「无选中则取第一条」互补）。
    fn accept(view: &gpui::Entity<Self>, window: &mut Window, cx: &mut App) -> bool {
        let Some(topic) = view.read(cx).selected_topic().map(str::to_string) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(topic.clone()));
        let state = view.read(cx).state.clone();
        state.update(cx, |s, cx| {
            s.draft = Some(DraftFill {
                topic: Some(topic),
                payload: String::new(),
            });
            cx.notify();
        });
        window.close_dialog(cx);
        true
    }
}

/// 行内文本行：左侧完整主题，右侧灰字厂别·群组（对齐原版 tooltip 信息）。
fn meta_line(topic: String, meta: String, muted: Hsla) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(Label::new(topic))
        .child(Label::new(meta).text_size(px(11.)).text_color(muted))
        .into_any_element()
}

/// 结果行的主题色快照（render 时取自当前主题，行闭包只传结构体）
#[derive(Clone, Copy)]
struct RowColors {
    sel: Hsla,
    hover: Hsla,
    muted: Hsla,
}

/// 单行结果：选中底色 + 单击选中 / 双击采纳。
fn topic_row(
    ix: usize,
    topic: String,
    meta: String,
    is_sel: bool,
    colors: RowColors,
    view: gpui::Entity<ResultsView>,
) -> AnyElement {
    div()
        .id(("topic-row", ix))
        .w_full()
        .px_2()
        .py_0p5()
        .font_family("Consolas")
        .when(is_sel, |row| row.bg(colors.sel))
        .hover(move |st| st.bg(colors.hover))
        .on_click({
            let view = view.clone();
            move |ev: &gpui::ClickEvent, window, cx| {
                let double = ev.click_count() >= 2;
                view.update(cx, |this, cx| {
                    this.selected = ix;
                    cx.notify();
                });
                if double {
                    ResultsView::accept(&view, window, cx);
                }
            }
        })
        .child(meta_line(topic, meta, colors.muted))
        .into_any_element()
}

impl Render for ResultsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 仅在关键字变化时重算匹配并 reset 列表（reset 清滚动锚点，见字段注释）；
        // 对齐原版语义：任何输入变化都把选中重置回第 0 行。
        let query = self.search.read(cx).value().trim().to_string();
        if self.last_query.as_deref() != Some(query.as_str()) {
            self.last_query = Some(query.clone());
            self.matched = filter_topics(&self.entries, &query)
                .into_iter()
                .filter_map(|i| self.entries.get(i).cloned())
                .collect();
            self.selected = 0;
            self.list.reset(self.matched.len().min(MAX_RESULTS));
        }

        let total = self.entries.len();
        let matched = self.matched.len();
        let count_text = if total == 0 {
            "（暂无主题数据，请先连接并执行主题发现）".to_string()
        } else if matched > MAX_RESULTS {
            format!("匹配 {matched} / 共 {total} 条，仅显示前 {MAX_RESULTS} 条")
        } else {
            format!("匹配 {matched} / 共 {total} 条")
        };
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().colors.border;
        let colors = RowColors {
            sel: cx.theme().colors.selection,
            hover: cx.theme().colors.list_hover,
            muted,
        };
        let view = cx.entity();

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(Label::new(count_text).text_size(px(12.)).text_color(muted))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(border)
                    // 空态不是空白：给出下一步指引（对齐原版提示）
                    .when(total == 0, |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .child(Label::new("暂无主题数据").text_color(muted))
                    })
                    .when(total > 0, |d| {
                        d.child(list(self.list.clone(), {
                            let view = view.clone();
                            move |ix, _, cx| {
                                let (topic, meta, is_sel) = {
                                    let this = view.read(cx);
                                    let Some(e) = this.matched.get(ix) else {
                                        return div().into_any_element();
                                    };
                                    (
                                        e.topic.clone(),
                                        format!("{} · {}", e.factory, e.group_label),
                                        ix == this.selected,
                                    )
                                };
                                topic_row(ix, topic, meta, is_sel, colors, view.clone())
                            }
                        }))
                    }),
            )
    }
}

/// 对话框 footer：提示文案 + 关闭 + 使用该主题（无匹配时置灰）。
fn dialog_footer(
    has_match: bool,
    results: gpui::Entity<ResultsView>,
    muted: gpui::Hsla,
) -> DialogFooter {
    DialogFooter::new()
        .child(
            Label::new("回车或双击：复制主题并填入发布栏")
                .text_size(px(12.))
                .text_color(muted),
        )
        .child(Button::new("ts-close").label("关闭").on_click(|_, window, cx| {
            window.close_dialog(cx);
        }))
        .child(
            Button::new("ts-use")
                .primary()
                .label("使用该主题")
                .disabled(!has_match)
                .on_click(move |_, window, cx| {
                    ResultsView::accept(&results, window, cx);
                }),
        )
}

/// 打开主题搜索对话框。入口：状态栏「主题」菜单 / 工具菜单 / Ctrl+Shift+F。
pub fn open_topic_search_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
) {
    // 打开时对发现树快照（原版行为：不持有发现树引用）
    let entries = {
        let s = state.read(cx);
        flatten_agent_map(s.discovery.tree())
    };
    let search = cx.new(|cx| {
        InputState::new(window, cx).placeholder("搜索 IP / 设备名 / 主题片段，空格分隔多个关键字")
    });
    let list = ListState::new(0, ListAlignment::Top, px(300.));
    let results = cx.new(|cx| ResultsView::new(entries, search.clone(), state, list, cx));

    let first_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first_focus.replace(false) {
            search.focus_handle(cx).focus(window, cx);
        }
        // builder 每帧重调，「使用该主题」的置灰随匹配数动态变化
        let has_match = results.read(cx).matched_count() > 0;
        let footer = dialog_footer(has_match, results.clone(), cx.theme().muted_foreground);
        // ↓/↑ 移动选中行（对齐原版搜索框方向键导航）。
        // 关键：低层 key listener 先于 action bindings 派发（gpui
        // finish_dispatch_key_event 顺序），焦点在输入框时父容器也能收到；
        // 处理后 stop_propagation 跳过 action 阶段，输入框的 MoveDown
        // （会把按键消费成光标移动）便不会触发。
        let key_nav = {
            let results = results.clone();
            move |ev: &KeyDownEvent, _window: &mut Window, cx: &mut App| {
                let key = ev.keystroke.key.as_str();
                if key != "down" && key != "up" {
                    return; // 其余按键不拦截，输入框正常工作
                }
                let m = &ev.keystroke.modifiers;
                if m.control || m.alt || m.platform || m.shift {
                    return;
                }
                let moved = results.update(cx, |this, cx| {
                    if this.matched.is_empty() {
                        return false;
                    }
                    let last = this.matched.len() - 1;
                    let next = if key == "down" {
                        (this.selected + 1).min(last)
                    } else {
                        this.selected.saturating_sub(1)
                    };
                    if next != this.selected {
                        this.selected = next;
                        cx.notify();
                    }
                    true
                });
                if moved {
                    let list = results.read(cx).list.clone();
                    list.scroll_to_reveal_item(results.read(cx).selected);
                }
                cx.stop_propagation();
            }
        };
        dialog
            .title("搜索主题")
            .w(px(720.))
            .child(
                v_flex()
                    .h(px(400.))
                    .gap_2()
                    .on_key_down(key_nav)
                    .child(
                        Input::new(&search)
                            .small()
                            .prefix(Icon::new(IconName::Search).small()),
                    )
                    .child(results.clone()),
            )
            .footer(footer)
            // 回车 = 采纳当前选中（原版：选中项，否则第一条；无匹配保持打开）
            .on_ok({
                let results = results.clone();
                move |_, window, cx| ResultsView::accept(&results, window, cx)
            })
    });
}

#[cfg(test)]
mod tests {
    // 注意：此处刻意不用 `use super::*`——glob 会把本文件的类型/derive 全部
    // 拉进测试作用域，与文件内其他 item 组合时会引爆 rustc 的
    // recursion limit（表现为「expanding #[test]」报错）。显式路径安全。
    use crate::discovery::{AgentApp, AgentInfo};

    fn agent(factory: &str, group: &str, device: &str) -> AgentInfo {
        AgentInfo {
            factory: factory.to_string(),
            app: AgentApp::RsAgent,
            group: group.to_string(),
            device: device.to_string(),
            topic: format!("{factory}/rs_agent/{group}/{device}"),
        }
    }

    #[test]
    fn relative_group_label_strips_factory_and_py_agent() {
        assert_eq!(
            super::relative_group_label("ha03", "ha03/py_agent/ha03_l_cxj"),
            "ha03_l_cxj"
        );
        assert_eq!(super::relative_group_label("ha01", "ha01/g2"), "g2");
        assert_eq!(super::relative_group_label("ha01", "g2"), "g2");
    }

    #[test]
    fn flatten_sorts_by_topic_and_dedups() {
        let mut tree: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<AgentInfo>>> =
            std::collections::BTreeMap::new();
        {
            let g1 = vec![agent("ha03", "g1", "b_10.0.0.2"), agent("ha03", "g1", "a_10.0.0.1")];
            tree.entry("ha03".to_string()).or_default().insert("ha03/py_agent/g1".to_string(), g1);
        }
        {
            let g2 = vec![agent("ha01", "g2", "c_10.0.0.3")];
            tree.entry("ha01".to_string()).or_default().insert("ha01/g2".to_string(), g2);
        }
        let entries = super::flatten_agent_map(&tree);
        let topics: Vec<&str> = entries.iter().map(|e| e.topic.as_str()).collect();
        assert_eq!(
            topics,
            [
                "ha01/rs_agent/g2/c_10.0.0.3",
                "ha03/rs_agent/g1/a_10.0.0.1",
                "ha03/rs_agent/g1/b_10.0.0.2",
            ]
        );
        assert_eq!(entries[0].group_label, "g2");
    }

    #[test]
    fn filter_topics_case_insensitive_and_tokens() {
        let mk = |topic: &str, factory: &str, group: &str| super::TopicEntry {
            topic: topic.to_string(),
            factory: factory.to_string(),
            group_label: group.to_string(),
        };
        let entries = vec![
            mk("ha01/rs_agent/g1/a_10.1.1.1", "ha01", "g1"),
            mk("ha03/py_agent/g2/b_10.2.2.2", "ha03", "g2"),
        ];
        // 空 query（含纯空白）→ 全部
        assert_eq!(super::filter_topics(&entries, "").len(), 2);
        assert_eq!(super::filter_topics(&entries, "   ").len(), 2);
        // 大小写不敏感
        assert_eq!(super::filter_topics(&entries, "HA01"), vec![0]);
        // 多关键字 AND（空格分隔）
        assert_eq!(super::filter_topics(&entries, "ha03   10.2.2.2"), vec![1]);
        assert!(super::filter_topics(&entries, "ha01 ha03").is_empty());
    }

    #[test]
    fn select_topic_bounds_and_hit() {
        let entries = vec![
            mk_entry("t/aaa"),
            mk_entry("t/bbb"),
        ];
        // 空列表 / 越界 → None（采纳动作据此保持对话框打开）
        assert_eq!(super::select_topic(&[], 0), None);
        assert_eq!(super::select_topic(&entries, 2), None);
        // 界内 → 对应主题
        assert_eq!(super::select_topic(&entries, 0), Some("t/aaa"));
        assert_eq!(super::select_topic(&entries, 1), Some("t/bbb"));
    }

    fn mk_entry(topic: &str) -> super::TopicEntry {
        super::TopicEntry {
            topic: topic.to_string(),
            factory: "f".to_string(),
            group_label: "g".to_string(),
        }
    }
}
