//! PDF 预览左栏的栏顶（切换缩略图和目录、目录搜索框）和目录各行的绘制。
//!
//! 行的样式与大纲面板相同：每深一层缩进 `TREE_INDENT`，有下级的条目行首是箭头，行尾是页码。
//! 可点击的位置记入 `Hits::pdf_contents`。

use std::f32::consts::FRAC_PI_2;

use cpui_render::{Font, Frame, Rect};
use winc_i18n::t;
use winc_layout::PANEL_FIELD;
use winc_theme::{RADIUS_ROW, TREE_INDENT, TREE_ROW};

use crate::app::preview::pdf::ContentsTarget;
use crate::app::{App, Focus, Hover, outline_has_children};
use crate::icons;
use crate::view::{
    ScrollArea, draw_empty_state, draw_scrollbar, draw_search_field, drawn_scroll, ellipsize,
    icon_center_y, row_color, ui_text, ui_text_small,
};

/// 栏顶切换按钮一行的高度（逻辑像素）。
const SWITCH: f32 = 32.0;
/// 栏顶各部件与栏边缘的距离（逻辑像素）。
const INSET: f32 = 8.0;
/// 搜索框与目录第一行之间的距离（逻辑像素）。
const SEARCH_GAP: f32 = 6.0;
/// 第一级箭头的中心、标题离列表左边的距离（逻辑像素）。
const ARROW: f32 = 18.0;
const LABEL: f32 = 30.0;

/// 在左栏 `strip` 的顶部画切换按钮，显示目录且有书签时下面还有搜索框。只画 `visible` 以内的
/// 部分，返回栏顶的高度。
pub(super) fn draw_head(app: &mut App, frame: &mut Frame<'_>, strip: Rect, visible: Rect) -> f32 {
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    let outline = app.state.pdf_strip_outline;
    let tabs = [
        (
            ContentsTarget::Thumbnails,
            t!("preview-pdf-strip-pages"),
            !outline,
        ),
        (
            ContentsTarget::Outline,
            t!("preview-pdf-strip-outline"),
            outline,
        ),
    ];
    let w = (strip.w - INSET * 2.0) / tabs.len() as f32;
    for (i, (target, title, selected)) in tabs.into_iter().enumerate() {
        let tab = Rect::new(
            strip.x + INSET + i as f32 * w,
            strip.y + 4.0,
            w,
            SWITCH - 8.0,
        );
        let hovered = app.pointer.hover == Hover::PdfContents(target);
        if let Some(color) = row_color(p, selected, false, hovered) {
            frame.rect_clipped(tab, RADIUS_ROW, color, visible);
        }
        let size = app.fonts.ui_small;
        let title = ellipsize(frame, title, size, (w - 8.0).max(0.0));
        let x = tab.x + (w - frame.measure(Font::ui(size), &title)) / 2.0;
        let color = if selected { p.text } else { p.text_muted };
        ui_text_small(frame, app, x.round(), tab, &title, color, visible);
        app.hits.pdf_contents.push((tab.intersect(visible), target));
    }
    if !outline || app.preview.pdf.contents.items.is_empty() {
        return SWITCH;
    }
    let y = strip.y + SWITCH;
    let search = Rect::new(strip.x + INSET, y, strip.w - INSET * 2.0, PANEL_FIELD);
    let mut field = std::mem::take(&mut app.preview.pdf.contents.filter);
    let placeholder = t!("preview-pdf-strip-search");
    let (base, focus) = (p.sidebar_bg, Focus::PdfSearch);
    frame.within(visible, |frame| {
        draw_search_field(app, frame, search, base, &mut field, focus, placeholder);
    });
    app.preview.pdf.contents.filter = field;
    let hit = (search.intersect(visible), ContentsTarget::Search);
    app.hits.pdf_contents.push(hit);
    SWITCH + PANEL_FIELD + SEARCH_GAP
}

/// 在左栏的 `list` 中画目录，只画 `visible` 以内的部分。
pub(super) fn draw_list(app: &mut App, frame: &mut Frame<'_>, list: Rect, visible: Rect) {
    app.preview.pdf.strip = visible;
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    let rows = app.preview.pdf.contents.rows();
    let empty = match app.preview.pdf.outline.as_deref() {
        None => Some(t!("workspace-outline-reading")),
        Some([]) => Some(t!("workspace-outline-no-bookmarks")),
        Some(_) if rows.is_empty() => Some(t!("preview-pdf-strip-no-match")),
        Some(_) => None,
    };
    if let Some(title) = empty {
        app.preview.pdf.strip_height = 0.0;
        frame.within(visible, |frame| {
            draw_empty_state(app, frame, (list, list), title, None);
        });
        return;
    }

    let content = rows.len() as f32 * TREE_ROW + INSET;
    app.preview.pdf.strip_height = content;
    let highlight = app.pdf_contents_highlight(&rows);
    if let Some(item) = highlight
        && let Some(row) = rows.iter().position(|&i| i == item)
    {
        app.reveal_pdf_contents(item, row, TREE_ROW);
    }
    let focused = app.focus == Focus::PdfContents;
    let filtering = app.preview.pdf.contents.filtering();
    let pdf = &mut app.preview.pdf;
    pdf.strip_scroll = pdf.strip_scroll.clamp(0.0, (content - list.h).max(0.0));
    let position = pdf.strip_scroll;
    let scroll = drawn_scroll(position);
    let first = (scroll / TREE_ROW).floor() as usize;
    let shown = (list.h / TREE_ROW).ceil() as usize + 1;
    for (v, &i) in rows.iter().enumerate().skip(first).take(shown) {
        let y = list.y + v as f32 * TREE_ROW - scroll;
        let row = Rect::new(list.x, y, list.w, TREE_ROW);
        let item = &app.preview.pdf.contents.items[i];
        let hovered = matches!(
            app.pointer.hover,
            Hover::PdfContents(ContentsTarget::Row(h) | ContentsTarget::Arrow(h)) if h == i
        );
        let pill = Rect::new(row.x + INSET, row.y + 1.0, row.w - INSET * 2.0, row.h - 2.0);
        if let Some(color) = row_color(p, highlight == Some(i), focused, hovered) {
            frame.rect_clipped(pill, RADIUS_ROW, color, visible);
        }
        let band = pill.intersect(visible);
        let indent = row.x + item.depth as f32 * TREE_INDENT;
        // 箭头在行内，先于整行记下：命中时按记下的先后取第一个。
        if !filtering && outline_has_children(&app.preview.pdf.contents.items, i) {
            let open = if app.preview.pdf.contents.is_collapsed(i) {
                0.0
            } else {
                FRAC_PI_2
            };
            let center = (indent + ARROW, icon_center_y(app, row, app.fonts.ui));
            icons::chevron_turned(frame, center, 6.0, open, p.text_dim, visible);
            let arrow = Rect::new(center.0 - 8.0, band.y, 16.0, band.h).intersect(band);
            app.hits
                .pdf_contents
                .push((arrow, ContentsTarget::Arrow(i)));
        }
        let mut right = pill.right() - 6.0;
        if item.line != usize::MAX {
            let number = (item.line + 1).to_string();
            right -= frame.measure(Font::ui(app.fonts.ui_small), &number);
            ui_text_small(frame, app, right, row, &number, p.text_muted, visible);
            right -= INSET;
        }
        let x = indent + LABEL;
        let title = ellipsize(frame, &item.name, app.fonts.ui, (right - x).max(0.0));
        // 过滤时只因下级匹配而列出的上级用次要色。
        let color = if filtering && !app.preview.pdf.contents.is_match(i) {
            p.text_muted
        } else {
            p.text
        };
        ui_text(frame, app, x, row, &title, color, visible);
        app.hits.pdf_contents.push((band, ContentsTarget::Row(i)));
    }
    // 滑入、滑出期间不画滚动条。
    if visible.w >= list.w {
        let owner = app.editor.active().map_or(0, |doc| doc.id.0);
        draw_scrollbar(
            app,
            frame,
            ScrollArea::PdfStrip,
            owner,
            list,
            position,
            content,
        );
    }
}
