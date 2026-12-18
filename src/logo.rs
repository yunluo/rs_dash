//! 应用 Logo：内嵌 PNG 只解码一次，标题栏与「关于软件」共用同一张位图
//! （cpui 的 `Bitmap` 克隆共享像素与缓存键，避免每帧重复解码/缩放）。

use cpui::Bitmap;
use std::sync::OnceLock;

/// 产品 Logo（128×128 PNG，由 assets/app.ico 的 128 尺寸提取）。
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// 返回内嵌 Logo 位图；解码失败时返回 None，调用方回退为纯文字 / 占位图标。
pub fn bitmap() -> Option<&'static Bitmap> {
    static BITMAP: OnceLock<Option<Bitmap>> = OnceLock::new();
    BITMAP
        .get_or_init(|| match Bitmap::from_png(LOGO_PNG) {
            Ok(bitmap) => Some(bitmap),
            Err(e) => {
                log::warn!("内嵌 Logo 解码失败: {e}");
                None
            }
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::bitmap;

    #[test]
    fn embedded_logo_decodes() {
        let bitmap = bitmap().expect("内嵌 logo.png 应可解码");
        assert_eq!(bitmap.size(), (128, 128));
    }
}
