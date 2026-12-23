//! 主题搜索对话框：按关键字（空格分隔，多关键字 AND）过滤发现树里的主题，
//! 选中/双击后复制完整主题并填入发布栏。
//!
//! 入口：状态栏「主题」菜单首项「搜索主题…」/ 工具菜单「搜索主题」（Ctrl+Shift+F）。

use crate::discovery::AgentInfo;
use crate::state::{AppState, DraftFill};
use cpui::Ui;
use std::collections::{BTreeMap, HashSet};

/// 单次渲染结果上限（对齐原版 _MAX_RESULTS）
const MAX_RESULTS: usize = 1000;

/// 一条可搜索条目：完整主题 + 厂别 + 相对群组显示名
#[derive(Clone, Debug)]
pub struct TopicEntry {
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
fn select_topic(matched: &[TopicEntry], selected: usize) -> Option<&str> {
    matched.get(selected).map(|e| e.topic.as_str())
}

/// 搜索对话框的状态。
#[derive(Default)]
pub struct TopicSearchView {
    /// 打开时对发现树做的快照
    pub entries: Vec<TopicEntry>,
    /// 搜索框内容
    pub query: String,
    /// 选中行下标
    pub selected: usize,
    /// 当前关键字（用于判断是否需要重新过滤）
    last_query: Option<String>,
    /// 上次过滤结果的条目下标（query 不变时直接复用，打开期间每帧零重算）
    matched_indices: Vec<usize>,
    /// 是否已经拍过快照（打开时拍一次）
    opened: bool,
}

impl TopicSearchView {
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前匹配条目在 `entries` 里的下标（query 未变时复用缓存）。
    fn matched_indices(&mut self) -> &[usize] {
        let query = self.query.trim().to_string();
        if self.last_query.as_deref() != Some(query.as_str()) {
            self.last_query = Some(query.clone());
            self.selected = 0;
            self.matched_indices = filter_topics(&self.entries, &query);
        }
        &self.matched_indices
    }
}

/// 打开主题搜索对话框（状态栏「主题」菜单 / 工具菜单 / Ctrl+Shift+F）。
pub fn render(view: &mut TopicSearchView, state: &mut AppState, ui: &mut Ui<'_>) {
    let t = ui.theme();
    let muted = t.muted_foreground;
    let border = t.border;
    let sel_bg = t.selection;
    let hover_bg = t.muted;

    if !ui.is_dialog_open("topic_search") {
        // 对话框关闭：下次打开时重新拍快照
        view.opened = false;
        view.last_query = None;
        view.matched_indices.clear();
        return;
    }
    if !view.opened {
        // 打开时对发现树快照（原版行为：不持有发现树引用）
        view.entries = flatten_agent_map(state.discovery.tree());
        view.last_query = None;
        view.matched_indices.clear();
        view.opened = true;
    }

    let total = view.entries.len();
    let matched_count = view.matched_indices().len();
    let count_text = if total == 0 {
        "（暂无主题数据，请先连接并执行主题发现）".to_string()
    } else if matched_count > MAX_RESULTS {
        format!("匹配 {matched_count} / 共 {total} 条，仅显示前 {MAX_RESULTS} 条")
    } else {
        format!("匹配 {matched_count} / 共 {total} 条")
    };

    let mut query = view.query.clone();
    let mut accept = false;
    let mut selected = view.selected;

    ui.dialog("topic_search")
        .title("搜索主题")
        .children(|ui| {
            ui.column().w_fill().h(400.0).gap(8.0).children(|ui| {
                ui.text(count_text).text_size(12.0).text_color(muted);
                let input = ui
                    .text_input(&mut query)
                    .small()
                    .icon(cpui::IconName::Search)
                    .placeholder("搜索 IP / 设备名 / 主题片段，空格分隔多个关键字")
                    .response();
                // 回车 = 采纳当前选中项（对齐原版 returnPressed；无匹配保持打开）
                if input.submitted() && matched_count > 0 {
                    accept = true;
                }
                // ↓/↑ 移动选中行（对齐原版搜索框方向键导航）
                if ui.key_pressed_on(&input, cpui::Key::Down) && matched_count > 0 {
                    selected = (selected + 1).min(matched_count - 1);
                }
                if ui.key_pressed_on(&input, cpui::Key::Up) {
                    selected = selected.saturating_sub(1);
                }
                // 结果列表：从缓存的匹配下标记取（不每帧重新过滤/克隆）
                let matched = &view.matched_indices;
                let entries = &view.entries;
                ui.container(cpui::Style::column().w_fill().h_fill().border(1.0, border))
                    .children(|ui| {
                        if matched.is_empty() {
                            ui.column().w_fill().h_fill().center().children(|ui| {
                                ui.text("暂无主题数据").text_color(muted);
                            });
                            return;
                        }
                        ui.list(matched_count.min(MAX_RESULTS))
                            .row_height(26.0)
                            .h_fill()
                            .show(|ui, row| {
                                let Some(&entry_ix) = matched.get(row) else { return };
                                let Some(e) = entries.get(entry_ix) else { return };
                                let is_sel = row == selected;
                                let fg = t.foreground;
                                let (_, resp) = ui
                                    .row()
                                    .w_fill()
                                    .px(8.0)
                                    .py(2.0)
                                    .gap(8.0)
                                    .items_center()
                                    .justify_between()
                                    .when(is_sel, |r| r.bg(sel_bg))
                                    // 悬停不覆盖选中态，选中行始终可辨认
                                    .hover(move |s| if is_sel { s } else { s.bg(hover_bg) })
                                    .children_with_response(|ui| {
                                        ui.text(e.topic.clone()).mono().text_color(fg);
                                        ui.text(format_args!("{} · {}", e.factory, e.group_label))
                                            .text_size(11.0)
                                            .text_color(muted);
                                    });
                                if resp.clicked() {
                                    selected = row;
                                }
                                if resp.double_clicked() {
                                    accept = true;
                                }
                            });
                    });
                // footer：提示 + 关闭 + 使用该主题
                ui.row().w_fill().gap(8.0).justify_between().children(|ui| {
                    ui.text("回车或双击：复制主题并填入发布栏")
                        .text_size(12.0)
                        .text_color(muted);
                    ui.row().gap(8.0).children(|ui| {
                        if ui.button("关闭").clicked() {
                            ui.close_dialog("topic_search");
                        }
                        let use_btn = ui
                            .button("使用该主题")
                            .primary()
                            .disabled(matched_count == 0)
                            .response();
                        if use_btn.clicked() {
                            accept = true;
                        }
                    });
                });
            });
        });

    // 回车 = 采纳当前选中（无匹配保持打开）
    if ui.action(crate::Action::OpenTopicSearch) {
        // 快捷键只负责打开对话框（对话框内回车由输入框处理）
    }
    if accept {
        let topic = view
            .matched_indices
            .get(selected)
            .and_then(|&ix| select_topic(&view.entries, ix))
            .map(str::to_string);
        if let Some(topic) = topic {
            ui.copy_text(topic.clone());
            state.draft = Some(DraftFill {
                topic: Some(topic),
                payload: String::new(),
            });
            ui.close_dialog("topic_search");
        }
    }
    view.query = query;
    view.selected = selected;
}

/// 状态栏菜单里的「搜索主题…」：打开对话框。
pub fn open(ui: &mut Ui<'_>) {
    ui.open_dialog("topic_search");
}

#[cfg(test)]
mod tests {
    // 注意：此处刻意不用 `use super::*`——glob 会把本文件的类型/derive 全部
    // 拉进测试作用域，与文件内其他 item 组合时会引爆 rustc 的 recursion limit。
    use crate::discovery::AgentInfo;

    fn agent(factory: &str, group: &str, device: &str) -> AgentInfo {
        AgentInfo {
            factory: factory.to_string(),
            group: group.to_string(),
            device: device.to_string(),
            topic: format!("{factory}/py_agent/{group}/{device}"),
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
        let mut tree: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, Vec<AgentInfo>>,
        > = std::collections::BTreeMap::new();
        {
            let g1 = vec![
                agent("ha03", "g1", "b_10.0.0.2"),
                agent("ha03", "g1", "a_10.0.0.1"),
            ];
            tree.entry("ha03".to_string())
                .or_default()
                .insert("ha03/py_agent/g1".to_string(), g1);
        }
        {
            let g2 = vec![agent("ha01", "g2", "c_10.0.0.3")];
            tree.entry("ha01".to_string())
                .or_default()
                .insert("ha01/g2".to_string(), g2);
        }
        let entries = super::flatten_agent_map(&tree);
        let topics: Vec<&str> = entries.iter().map(|e| e.topic.as_str()).collect();
        assert_eq!(
            topics,
            [
                "ha01/py_agent/g2/c_10.0.0.3",
                "ha03/py_agent/g1/a_10.0.0.1",
                "ha03/py_agent/g1/b_10.0.0.2",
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
            mk("ha01/py_agent/g1/a_10.1.1.1", "ha01", "g1"),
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
        let entries = vec![mk_entry("t/aaa"), mk_entry("t/bbb")];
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