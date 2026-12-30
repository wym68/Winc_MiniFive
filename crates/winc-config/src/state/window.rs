//! 窗口位置和设置窗口的视图在状态文件中的读写。

use std::collections::BTreeMap;

use super::{SettingsView, WindowFrame};
use crate::json::Json;

/// 返回写进 `state.json` 的窗口大小和位置，格式见 [`window_frame`]。
pub(super) fn window_json(frame: &WindowFrame) -> Json {
    let mut window = vec![
        ("width", Json::Number(frame.width)),
        ("height", Json::Number(frame.height)),
        ("scale", Json::Number(frame.scale)),
        ("maximized", Json::Bool(frame.maximized)),
    ];
    if frame.fullscreen {
        window.push(("fullscreen", Json::Bool(true)));
    }
    if let Some((x, y)) = frame.position {
        window.push(("x", Json::Number(x)));
        window.push(("y", Json::Number(y)));
    }
    Json::object(window)
}

pub(super) fn window_frame(json: &BTreeMap<String, Json>) -> Option<WindowFrame> {
    let number = |key: &str| json.get(key).and_then(Json::as_number);
    let (width, height, scale) = (number("width")?, number("height")?, number("scale")?);
    (width > 0.0 && height > 0.0 && scale > 0.0).then_some(WindowFrame {
        position: number("x").zip(number("y")),
        width,
        height,
        scale,
        maximized: json
            .get("maximized")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        fullscreen: json
            .get("fullscreen")
            .and_then(Json::as_bool)
            .unwrap_or(false),
    })
}

/// 读取上次关闭设置时停留的分类页与滚动位置；缺少页名或数值非法时忽略该项。
pub(super) fn settings_view(object: &BTreeMap<String, Json>) -> Option<SettingsView> {
    let page = object
        .get("page")
        .and_then(Json::as_str)
        .filter(|page| !page.is_empty())?
        .to_owned();
    let finite = |key| {
        object
            .get(key)
            .and_then(Json::as_number)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map_or(0.0, |v| v as f32)
    };
    Some(SettingsView {
        page,
        scroll: finite("scroll"),
        nav_scroll: finite("navScroll"),
    })
}

pub(super) fn settings_view_json(view: &SettingsView) -> Json {
    let finite = |v: f32| {
        if v.is_finite() && v > 0.0 {
            f64::from(v)
        } else {
            0.0
        }
    };
    Json::object(vec![
        ("page", Json::String(view.page.clone())),
        ("scroll", Json::Number(finite(view.scroll))),
        ("navScroll", Json::Number(finite(view.nav_scroll))),
    ])
}
