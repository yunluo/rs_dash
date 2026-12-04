use gpui_kit::component::h_flex;
use gpui_kit::*;

pub struct StatusBarView;

impl StatusBarView {
    pub fn new() -> Self {
        Self
    }
}

impl Render for StatusBarView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w_full()
            .h(px(28.))
            .px_2()
            .items_center()
            .gap_3()
            .text_size(px(12.))
            .child("状态栏（占位）")
    }
}
