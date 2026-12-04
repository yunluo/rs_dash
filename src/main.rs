mod bridge;
mod commands;
mod config;
mod discovery;
mod echo_filter;
mod mqtt_worker;
mod state;
mod store;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::*;

struct HelloWorld;

impl Render for HelloWorld {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .font_family("Microsoft YaHei")
            .child(Label::new("rs_dash hello"))
            .child(Button::new("ok").primary().label("OK").on_click(|_, _, _| println!("clicked")))
    }
}

fn main() {
    application()
        .with_assets(assets::Assets)
        .run(|cx| {
            init(cx);
            open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| HelloWorld))
                .expect("failed to open window");
        });
}
