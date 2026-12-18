//! 菜单项 tooltip 的无头回归：状态栏「主题」「常用」下拉里的菜单项靠 tooltip 展示完整主题 /
//! payload（对齐 mqtt_dash）。这里钉住它依赖的 cpui 行为，升级 cpui 后若失效能立刻发现：
//!
//!   1. 打开菜单、指针没停在条目上时不显示 tooltip
//!   2. 多级子菜单里的条目，tooltip 紧贴该条目下方、左缘对齐，且不被菜单面板裁剪
//!   3. 下拉里的顶层条目同样生效
//!
//! 判定方式：`Offscreen` 出帧后统计 tooltip 背景色的大块填充（每行连续 ≥ 60px 的同色段，
//! 文字碎片不算——浅色主题的前景色与 tooltip 背景色相同）。

use cpui::{App, Color, Context, Offscreen, Rect, Theme, Ui};
use std::time::{Duration, Instant};

const TOPIC: &str = "ha01/py_agent/ha01_cxj/ha01_cxj_01_10.89.112.187";
const PAYLOAD: &str = "cmd:py_agent|install_dep|requests";

/// tooltip 背景色的大块填充范围（像素坐标，含两端）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fill {
    pixels: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

fn tooltip_fill(target: &Offscreen, color: Color) -> Option<Fill> {
    let snap = target.snapshot();
    let want = [
        (color.r * 255.0).round() as i32,
        (color.g * 255.0).round() as i32,
        (color.b * 255.0).round() as i32,
    ];
    let is_fill = |p: u32| {
        let got = [(p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff].map(|c| c as i32);
        got.iter().zip(want).all(|(&g, w)| (g - w).abs() <= 2)
    };
    const RUN: usize = 60;
    let (w, h) = (snap.width as usize, snap.height as usize);
    let mut fill: Option<Fill> = None;
    for y in 0..h {
        let row = &snap.pixels[y * w..(y + 1) * w];
        let mut x = 0;
        while x < w {
            if !is_fill(row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            while x < w && is_fill(row[x]) {
                x += 1;
            }
            if x - start < RUN {
                continue;
            }
            let run = Fill {
                pixels: x - start,
                x0: start,
                y0: y,
                x1: x - 1,
                y1: y,
            };
            fill = Some(match fill {
                None => run,
                Some(f) => Fill {
                    pixels: f.pixels + run.pixels,
                    x0: f.x0.min(run.x0),
                    y0: f.y0.min(run.y0),
                    x1: f.x1.max(run.x1),
                    y1: f.y1.max(run.y1),
                },
            });
        }
    }
    // 零星的同色小块不算 tooltip
    fill.filter(|f| f.pixels >= 500)
}

/// 与状态栏「主题」菜单同形：下拉 → 厂别子菜单 → 群组子菜单 → 设备项（tooltip = 完整主题）；
/// 「常用」下拉只有一个顶层条目（tooltip = payload）。
#[derive(Default)]
struct Menus {
    topic_btn: Option<Rect>,
    fav_btn: Option<Rect>,
    search: Option<Rect>,
    /// 厂别子菜单行的 y 范围（下拉展开后才有）
    factory_y: Option<(f32, f32)>,
    /// 群组子菜单行的 y 范围与其所在面板的左边缘（厂别子菜单展开后才有）
    group: Option<(f32, f32, f32)>,
    device: Option<Rect>,
    fav_item: Option<Rect>,
}

impl App for Menus {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.group = None;
        self.device = None;
        self.fav_item = None;
        ui.row()
            .w_fill()
            .h(32.0)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .children(|ui| {
                let btn = ui.button("主题（1）").outline().small().response();
                self.topic_btn = Some(btn.rect());
                ui.dropdown_menu(&btn).children(|ui| {
                    let r = ui.menu_item("搜索主题…").response();
                    self.search = Some(r.rect());
                    ui.menu_separator();
                    // 零尺寸画布只用来量出子菜单行的位置
                    let top = ui.canvas(0.0, 0.0).paint(|_| {}).rect();
                    ui.submenu("ha01").children(|ui| {
                        let inner_top = ui.canvas(0.0, 0.0).paint(|_| {}).rect();
                        ui.submenu("ha01_cxj").children(|ui| {
                            let d = ui
                                .menu_item("ha01_cxj_01_10.89.112.187")
                                .tooltip(TOPIC)
                                .response();
                            self.device = Some(d.rect());
                        });
                        let inner_bottom = ui.canvas(0.0, 0.0).paint(|_| {}).rect();
                        self.group = Some((inner_top.y, inner_bottom.y, inner_top.x));
                    });
                    let bottom = ui.canvas(0.0, 0.0).paint(|_| {}).rect();
                    self.factory_y = Some((top.y, bottom.y));
                });

                let btn = ui.button("常用（1）").outline().small().response();
                self.fav_btn = Some(btn.rect());
                ui.dropdown_menu(&btn).children(|ui| {
                    let r = ui
                        .menu_item("install_dep - 安装Python依赖")
                        .tooltip(PAYLOAD)
                        .response();
                    self.fav_item = Some(r.rect());
                });
            });
    }
}

struct Driver {
    r: Offscreen,
    ctx: Context,
    app: Menus,
    start: Instant,
    ms: u64,
}

impl Driver {
    fn new() -> Driver {
        let mut d = Driver {
            r: Offscreen::new(700.0, 420.0, 1.0).unwrap(),
            ctx: Context::new(Theme::light()),
            app: Menus::default(),
            start: Instant::now(),
            ms: 0,
        };
        d.frame();
        d.frame();
        d
    }

    fn frame(&mut self) {
        self.ms += 16;
        self.ctx.input.time = Some(self.start + Duration::from_millis(self.ms));
        let _ = self.ctx.frame(&mut self.r, &mut self.app);
    }

    /// 在 `at` 按下并松开（两次间隔足够大，不算双击）。
    fn click(&mut self, at: (f32, f32)) {
        self.ms += 1000;
        self.ctx.input.pointer = Some(at);
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.released = true;
        self.frame();
    }

    /// 指针停在 `at` 上连续出 `frames` 帧（每帧 16ms）。
    fn rest(&mut self, at: (f32, f32), frames: usize) {
        for _ in 0..frames {
            self.ctx.input.pointer = Some(at);
            self.frame();
        }
    }
}

fn center(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

/// tooltip 紧贴 `item` 下方、左缘与它对齐。
fn assert_below(item: Rect, fill: Fill) {
    let bottom = item.y + item.h;
    assert!(
        fill.y0 as f32 >= bottom && fill.y0 as f32 <= bottom + 12.0,
        "tooltip 应紧贴条目下方：{fill:?}，条目底边 {bottom}"
    );
    assert!(
        (fill.x0 as f32 - item.x).abs() <= 4.0,
        "tooltip 左缘应与条目对齐：{fill:?}，条目左边 {}",
        item.x
    );
}

#[test]
fn open_menu_alone_shows_no_tooltip() {
    let tip = Theme::light().tooltip;
    let mut d = Driver::new();
    let btn = d.app.topic_btn.expect("按钮已布局");
    d.click(center(btn));
    d.rest(center(btn), 60);
    assert!(
        tooltip_fill(&d.r, tip).is_none(),
        "指针没停在条目上时不应出现 tooltip"
    );
}

#[test]
fn nested_item_tooltip_shows_below_it_unclipped() {
    let tip = Theme::light().tooltip;
    let mut d = Driver::new();
    let btn = d.app.topic_btn.expect("按钮已布局");
    d.click(center(btn));
    d.rest(center(btn), 4);

    // 停在厂别行上：子菜单展开，行自身没有 tooltip
    let search = d.app.search.expect("下拉已展开");
    let (y0, y1) = d.app.factory_y.expect("厂别行");
    d.rest((search.x + 20.0, (y0 + y1) / 2.0), 30);
    let (gy0, gy1, gx) = d.app.group.expect("厂别子菜单已展开");
    assert!(
        tooltip_fill(&d.r, tip).is_none(),
        "停在子菜单行上不应出现 tooltip"
    );

    // 停在群组行上：二级子菜单展开，设备项还没被停在上面
    d.rest((gx + 20.0, (gy0 + gy1) / 2.0), 40);
    let device = d.app.device.expect("群组子菜单已展开");
    assert!(
        tooltip_fill(&d.r, tip).is_none(),
        "指针没停在设备项上时不应出现 tooltip"
    );

    // 停在设备项上
    d.rest(center(device), 30);
    let fill = tooltip_fill(&d.r, tip).expect("停在设备项上应显示 tooltip");
    assert_below(device, fill);
    assert!(
        fill.x1 as f32 > device.right() + 20.0,
        "tooltip 比菜单面板宽，应完整画出而不被裁剪：{fill:?}，条目右边 {}",
        device.right()
    );
}

#[test]
fn top_level_item_tooltip_shows_below_it() {
    let tip = Theme::light().tooltip;
    let mut d = Driver::new();
    let btn = d.app.fav_btn.expect("按钮已布局");
    d.click(center(btn));
    let item = d.app.fav_item.expect("常用下拉已展开");
    assert!(
        tooltip_fill(&d.r, tip).is_none(),
        "指针没停在条目上时不应出现 tooltip"
    );
    d.rest(center(item), 30);
    let fill = tooltip_fill(&d.r, tip).expect("停在常用命令项上应显示 tooltip");
    assert_below(item, fill);
}
