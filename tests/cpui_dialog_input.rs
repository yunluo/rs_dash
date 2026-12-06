//! cpui 探针的自动化回归：模态对话框里的输入框能否被点击聚焦并接收输入。
//!
//! 用 cpui 自带的 `Offscreen` + `Context` 做无头测试，比靠鼠标模拟可靠。
//! 探针里出现过「对话框中部分输入框点不动」的现象，这里把它钉成可复现的用例。

use cpui::{App, Context, Offscreen, Rect, Theme, Ui};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Form {
    main_value: String,
    dialog_value: String,
    open: bool,
    main_rect: Option<Rect>,
    dialog_rect: Option<Rect>,
    open_rect: Option<Rect>,
}

impl App for Form {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let r = ui.text_input(&mut self.main_value).response();
        self.main_rect = Some(r.rect());
        let b = ui.button("打开设置").response();
        self.open_rect = Some(b.rect());
        if b.clicked() {
            self.open = true;
        }
        if self.open {
            ui.open_dialog("settings");
            ui.dialog("settings").title("设置").children(|ui| {
                let r = ui.text_input(&mut self.dialog_value).response();
                self.dialog_rect = Some(r.rect());
            });
        }
    }
}

struct Driver {
    r: Offscreen,
    ctx: Context,
    app: Form,
    start: Instant,
    ms: u64,
}

impl Driver {
    fn new() -> Driver {
        let mut d = Driver {
            r: Offscreen::new(600.0, 400.0, 1.0).unwrap(),
            ctx: Context::new(Theme::dark()),
            app: Form::default(),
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

    fn type_text(&mut self, text: &str) {
        self.ctx.input.text.push_str(text);
        self.frame();
    }
}

/// 输入框的几何：取靠右的位置，避开文字本身。
fn text_point(rect: Rect) -> (f32, f32) {
    (rect.right() - 4.0, rect.y + rect.h / 2.0)
}

#[test]
fn main_window_input_takes_focus_and_text() {
    let mut d = Driver::new();
    let rect = d.app.main_rect.expect("输入框已布局");
    d.click(text_point(rect));
    d.type_text("abc");
    assert_eq!(d.app.main_value, "abc");
}

#[test]
fn dialog_input_takes_focus_and_text() {
    let mut d = Driver::new();
    let open = d.app.open_rect.expect("按钮已布局");
    d.click(text_point(open));
    assert!(d.app.open, "对话框已打开");
    d.frame();

    let rect = d.app.dialog_rect.expect("对话框里的输入框已布局");
    d.click(text_point(rect));
    d.type_text("xyz");
    assert_eq!(d.app.dialog_value, "xyz");
}

/// 探针里的设置对话框：6 行「标签 + 输入框」，逐个验证能不能聚焦并输入。
#[derive(Default)]
struct Rows {
    values: [String; 6],
    open: bool,
    rects: [Option<Rect>; 6],
    open_rect: Option<Rect>,
}

impl App for Rows {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let b = ui.button("打开设置").response();
        self.open_rect = Some(b.rect());
        if b.clicked() {
            self.open = true;
        }
        if self.open {
            ui.open_dialog("settings");
            ui.dialog("settings").title("设置").children(|ui| {
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("Broker 地址").w(110);
                    let r = ui.text_input(&mut self.values[0]).w_fill().placeholder("127.0.0.1").response();
                    self.rects[0] = Some(r.rect());
                });
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("端口").w(110);
                    let r = ui.text_input(&mut self.values[1]).w_fill().placeholder("1883").response();
                    self.rects[1] = Some(r.rect());
                });
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("心跳(秒)").w(110);
                    let r = ui.text_input(&mut self.values[2]).w_fill().placeholder("60").response();
                    self.rects[2] = Some(r.rect());
                });
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("Client ID").w(110);
                    let r = ui.text_input(&mut self.values[3]).w_fill().response();
                    self.rects[3] = Some(r.rect());
                });
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("用户名").w(110);
                    let r = ui.text_input(&mut self.values[4]).w_fill().response();
                    self.rects[4] = Some(r.rect());
                });
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("密码").w(110);
                    let r = ui.text_input(&mut self.values[5]).w_fill().password().response();
                    self.rects[5] = Some(r.rect());
                });
            });
        }
    }
}

struct RowDriver {
    r: Offscreen,
    ctx: Context,
    app: Rows,
    start: Instant,
    ms: u64,
}

impl RowDriver {
    fn new() -> RowDriver {
        let mut d = RowDriver {
            r: Offscreen::new(600.0, 500.0, 1.0).unwrap(),
            ctx: Context::new(Theme::dark()),
            app: Rows::default(),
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

    fn click(&mut self, at: (f32, f32)) {
        self.ms += 1000;
        self.ctx.input.pointer = Some(at);
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.released = true;
        self.frame();
    }

    fn type_text(&mut self, text: &str) {
        self.ctx.input.text.push_str(text);
        self.frame();
    }
}

#[test]
fn every_row_of_the_dialog_takes_focus() {
    let mut d = RowDriver::new();
    let open = d.app.open_rect.expect("按钮已布局");
    d.click(text_point(open));
    assert!(d.app.open, "对话框已打开");
    d.frame();

    for row in 0..6 {
        let rect = d.app.rects[row].expect("输入框已布局");
        d.click(text_point(rect));
        d.type_text(&row.to_string());
        assert_eq!(
            d.app.values[row], row.to_string(),
            "第 {row} 行输入框没能接收输入"
        );
    }
}