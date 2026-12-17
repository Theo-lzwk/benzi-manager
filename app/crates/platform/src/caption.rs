use windows::{
    core::{Result, BOOL},
    Win32::{
        Foundation::{COLORREF, HWND},
        Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
            DWMSBT_TRANSIENTWINDOW, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWM_SYSTEMBACKDROP_TYPE,
        },
        UI::Controls::MARGINS,
    },
};

/// 主窗口使用的系统背景材质。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowBackdrop {
    None,
    Acrylic,
    Mica,
}

impl WindowBackdrop {
    fn kind(self) -> DWM_SYSTEMBACKDROP_TYPE {
        match self {
            Self::None => DWMSBT_NONE,
            Self::Acrylic => DWMSBT_TRANSIENTWINDOW,
            Self::Mica => DWMSBT_MAINWINDOW,
        }
    }
}

fn set_backdrop(window: HWND, backdrop: WindowBackdrop) -> Result<()> {
    let kind = backdrop.kind();
    // SAFETY: DWM 同步读取栈上的 kind，长度为一个 DWM_SYSTEMBACKDROP_TYPE。
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&kind).cast(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    }
}

fn extend_frame(window: HWND, width: i32) -> Result<()> {
    let margins = MARGINS {
        cxLeftWidth: width,
        cxRightWidth: width,
        cyTopHeight: width,
        cyBottomHeight: width,
    };
    // SAFETY: margins 已完整初始化，栈上地址在 DWM 同步调用期间有效。
    unsafe { DwmExtendFrameIntoClientArea(window, &margins) }
}

/// 同步标题栏与客户区材质，仅在原生背景启用成功时返回 true。
pub fn set_window_appearance(window: HWND, dark: bool, backdrop: WindowBackdrop) -> Result<bool> {
    let dark_flag = BOOL::from(dark);
    // SAFETY: DWM 同步读取栈上的 dark_flag，长度为一个 BOOL。旧系统可忽略此属性。
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&dark_flag).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    };

    if backdrop != WindowBackdrop::None && set_backdrop(window, backdrop).is_ok() {
        let defaults = [COLORREF(DWMWA_COLOR_DEFAULT); 2];
        if let Err(error) = extend_frame(window, -1).and_then(|()| apply_colors(window, defaults)) {
            let _ = restore_window_appearance(window, dark);
            return Err(error);
        }
        return Ok(true);
    }

    restore_window_appearance(window, dark)?;
    Ok(false)
}

fn restore_window_appearance(window: HWND, dark: bool) -> Result<()> {
    // 切换原生材质失败时，也要尝试关闭窗口上先前启用的材质。
    let supported = set_backdrop(window, WindowBackdrop::None).is_ok();
    let frame = extend_frame(window, 0);
    let caption = set_caption_colors(window, dark);
    // 旧系统也可能不支持标题栏颜色，此时沿用系统默认配色。
    if supported {
        frame?;
        caption?;
    }
    Ok(())
}

#[test]
fn backdrop_maps_to_system_material() {
    assert_eq!(WindowBackdrop::None.kind(), DWMSBT_NONE);
    assert_eq!(WindowBackdrop::Acrylic.kind(), DWMSBT_TRANSIENTWINDOW);
    assert_eq!(WindowBackdrop::Mica.kind(), DWMSBT_MAINWINDOW);
}

// 对应 tokens.css 的 --panel 和 --text，COLORREF 按 BGR 存放。
fn colors(dark: bool) -> [COLORREF; 2] {
    if dark {
        [COLORREF(0x2b2826), COLORREF(0xe3e6e6)]
    } else {
        [COLORREF(0xf2f5f5), COLORREF(0x1f1d1c)]
    }
}

/// 同步系统标题栏颜色。旧版 Windows 不支持这些属性时保留系统默认值。
pub fn set_caption_colors(window: HWND, dark: bool) -> Result<()> {
    apply_colors(window, colors(dark))
}

fn apply_colors(window: HWND, palette: [COLORREF; 2]) -> Result<()> {
    for (attribute, color) in [DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR]
        .into_iter()
        .zip(palette)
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
