use windows::Win32::{
    Foundation::{COLORREF, HWND},
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR},
};

// 对应 tokens.css 的 --panel 和 --text，COLORREF 按 BGR 存放。
fn colors(dark: bool) -> [COLORREF; 2] {
    if dark {
        [COLORREF(0x2b2826), COLORREF(0xe3e6e6)]
    } else {
        [COLORREF(0xf2f5f5), COLORREF(0x1f1d1c)]
    }
}

/// 同步系统标题栏颜色。旧版 Windows 不支持这些属性时保留系统默认值。
pub fn set_caption_colors(window: HWND, dark: bool) -> windows::core::Result<()> {
    for (attribute, color) in [DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR]
        .into_iter()
        .zip(colors(dark))
    {
        // SAFETY: DWM 同步读取一个 COLORREF，指针在调用期间有效，长度与属性类型一致。
        unsafe {
            DwmSetWindowAttribute(
                window,
                attribute,
                std::ptr::from_ref(&color).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            )?;
        }
    }
    Ok(())
}

#[test]
fn theme_colors_match_panel_and_text() {
    assert_eq!(
        colors(true).map(|c| c.0.to_le_bytes()),
        [[38, 40, 43, 0], [230, 230, 227, 0]]
    );
    assert_eq!(
        colors(false).map(|c| c.0.to_le_bytes()),
        [[245, 245, 242, 0], [28, 29, 31, 0]]
    );
}
