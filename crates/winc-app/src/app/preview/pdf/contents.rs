//! PDF 预览左栏的目录：列出的条目、当前条目、展开收起，以及左栏在缩略图和目录之间的切换。
//!
//! 条目取自 [`PdfPreview::outline`]，与侧栏的大纲面板互不影响。两种模式共用左栏的滚动位置
//! （`PdfPreview::strip_scroll`），由当前显示的一种填写。

use std::collections::HashSet;

use cpui_render::Rect;
use winc_editor::DocumentId;
use winc_editor::symbols::Symbol;
use winc_preview::pdf::OutlineItem;

use super::PdfPreview;
use crate::app::workspace::outline::{contents_symbols, symbol_paths};
use crate::app::{App, Drag, Focus, outline_has_children};
use crate::field::TextField;

mod keys;

/// 缩略图栏的宽度（逻辑像素）。
const THUMBS_WIDTH: f32 = 136.0;
/// 目录栏的默认宽度（逻辑像素）。
const CONTENTS_WIDTH: f32 = 240.0;
/// 目录栏可以调整到的最小、最大宽度（逻辑像素）。
const CONTENTS_RANGE: (f32, f32) = (160.0, 480.0);
/// 调整目录栏时至少给正文留出的宽度（逻辑像素）。
const BODY_MIN: f32 = 320.0;
/// 目录栏右边缘可以拖动的范围：从边缘向右的宽度（逻辑像素）。栏内一侧留给滚动条。
const EDGE: f32 = 6.0;
/// 显示左栏所需的预览区域宽度（逻辑像素）：更窄时正文的页面过小。
const STRIP_MIN_AREA: f32 = 560.0;

/// 左栏中除缩略图以外可以点击的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentsTarget {
    /// 栏顶的「缩略图」。
    Thumbnails,
    /// 栏顶的「目录」。
    Outline,
    /// 有下级的条目行首的箭头，值为 [`Contents::items`] 的下标。
    Arrow(usize),
    /// 一个条目，值同上。
    Row(usize),
    /// 目录搜索框。
    Search,
    /// 目录栏的右边缘，拖动时调整宽度。
    Edge,
}

/// 目录的状态；换文件时清空，同一文件重新打开（LaTeX 重新编译）时保留。
#[derive(Default)]
pub struct Contents {
    /// 各条目：`line` 是指向的页（从 0 起），没有目标页时为 `usize::MAX`。
    pub items: Vec<Symbol>,
    /// 各条目在页内的位置：到页面上沿的距离与页高之比。
    tops: Vec<f32>,
    /// 各条目的路径，收起状态按它记录。
    paths: Vec<String>,
    /// 已收起的条目的路径。
    collapsed: HashSet<String>,
    /// 目录搜索框。
    pub filter: TextField,
    /// 过滤后列出的条目；没有过滤时为空。
    filtered: Vec<usize>,
    /// 键盘选中或刚点击的条目；正文滚动后为 `None`，突出显示当前读到的条目。
    pub(in crate::app) selected: Option<usize>,
    /// 上次滚动到可见的突出显示的条目：它改变时才再次滚动，用户滚动目录后不被拉回。
    pub(super) revealed: Option<usize>,
    /// 正在拖动右边缘时的宽度（逻辑像素），松开后记入状态文件。
    drag_width: Option<f32>,
}

impl Contents {
    /// 换成 `outline` 中的条目。
    pub(super) fn set_items(&mut self, outline: &[OutlineItem]) {
        let entries = (outline.iter()).map(|i| (i.title.as_str(), i.level, i.page));
        self.items = contents_symbols(entries);
        self.tops = outline.iter().map(|i| i.top.unwrap_or(0.0)).collect();
        self.paths = symbol_paths(&self.items);
        self.apply_filter();
    }

    /// 第 `i` 个条目是否已收起。
    pub(crate) fn is_collapsed(&self, i: usize) -> bool {
        self.collapsed.contains(&self.paths[i])
    }

    /// 依次列出的条目（[`Contents::items`] 的下标）：收起的条目的下级不列出。过滤时列出匹配的条目
    /// 和它们的各级上级，忽略收起状态。
    pub(crate) fn rows(&self) -> Vec<usize> {
        if self.filtering() {
            return self.filtered.clone();
        }
        let mut rows = Vec::new();
        let mut hidden_below = None;
        for (i, item) in self.items.iter().enumerate() {
            if hidden_below.is_some_and(|depth| item.depth > depth) {
                continue;
            }
            hidden_below = None;
            rows.push(i);
            if outline_has_children(&self.items, i) && self.is_collapsed(i) {
                hidden_below = Some(item.depth);
            }
        }
        rows
    }

    /// 是否正在按搜索框中的文字过滤。
    pub(crate) fn filtering(&self) -> bool {
        !self.filter.text().is_empty()
    }

    /// 第 `i` 个条目的标题是否匹配搜索框中的文字（不区分大小写）。
    pub(crate) fn is_match(&self, i: usize) -> bool {
        let query = self.filter.text().to_lowercase();
        self.items[i].name.to_lowercase().contains(&query)
    }

    /// 按搜索框中的文字重新过滤，并选中第一个匹配的条目。
    fn apply_filter(&mut self) {
        self.filtered.clear();
        self.selected = None;
        self.revealed = None;
        if !self.filtering() {
            return;
        }
        // 当前条目的各级上级中还没有列出的。
        let mut above: Vec<usize> = Vec::new();
        for i in 0..self.items.len() {
            let depth = self.items[i].depth;
            above.retain(|&a| self.items[a].depth < depth);
            if self.is_match(i) {
                self.filtered.append(&mut above);
                self.filtered.push(i);
                self.selected = self.selected.or(Some(i));
            } else {
                above.push(i);
            }
        }
    }

    /// 收起或展开第 `i` 个条目。
    fn toggle(&mut self, i: usize) {
        let path = &self.paths[i];
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.clone());
        }
    }
}

impl PdfPreview {
    /// 预览的是否为文档 `id`。
    fn shows(&self, id: DocumentId) -> bool {
        self.doc.is_some_and(|(doc, _)| doc == id)
    }

    /// 左栏是否放得下：不止一页，且预览区域不过窄。
    pub(crate) fn strip_fits(&self) -> bool {
        matches!(&self.pages, Some(Ok(pages)) if pages.len() > 1) && self.area.w >= STRIP_MIN_AREA
    }

    /// 记下正文左侧为左栏留出的宽度 `width`。宽度改变后正文重新排版，保持当前阅读位置。
    pub(crate) fn reserve_strip(&mut self, width: f32) {
        if std::mem::replace(&mut self.strip_reserved, width) != width {
            self.restore = self.restore.or(self.place);
        }
    }
}

impl App {
    /// 左栏完全露出时的宽度（逻辑像素）。
    pub(crate) fn pdf_strip_width(&self) -> f32 {
        if !self.state.pdf_strip_outline {
            return THUMBS_WIDTH;
        }
        let pdf = &self.preview.pdf;
        let wanted = pdf.contents.drag_width.or(self.state.pdf_strip_width);
        // 预览区域变窄时临时缩小，记下的宽度不变。
        let (min, max) = CONTENTS_RANGE;
        let max = max.min(pdf.area.w - BODY_MIN).max(min);
        wanted.unwrap_or(CONTENTS_WIDTH).clamp(min, max).round()
    }

    /// 目录栏右边缘可以拖动的范围（窗口坐标）；没有显示目录时为 `None`。
    pub(in crate::app) fn pdf_strip_edge(&self) -> Option<Rect> {
        let pdf = &self.preview.pdf;
        let shown = self.state.pdf_strip_outline && pdf.strip.w > 0.0;
        (shown && pdf.strip_motion.is_none())
            .then(|| Rect::new(pdf.strip.right(), pdf.area.y, EDGE, pdf.area.h))
    }

    /// 按下目录栏的右边缘 `x` 处：开始拖动，双击时恢复默认宽度。
    pub(in crate::app) fn press_pdf_strip_edge(&mut self, x: f32, double: bool) {
        if double {
            self.update_state(|state| state.pdf_strip_width = None);
        } else {
            let size = self.pdf_strip_width();
            self.pointer.drag = Drag::PdfStripEdge { start: x, size };
        }
        self.request_redraw();
    }

    /// 把目录栏拖动到宽度 `width`（逻辑像素）。
    pub(in crate::app) fn drag_pdf_strip(&mut self, width: f32) {
        self.preview.pdf.contents.drag_width = Some(width);
        // 限制到允许的范围，继续拖动和松开时都以显示的宽度为准。
        let shown = self.pdf_strip_width();
        self.preview.pdf.contents.drag_width = Some(shown);
        self.request_redraw();
    }

    /// 拖动结束：把目录栏的宽度记入状态文件。
    pub(in crate::app) fn remember_pdf_strip_width(&mut self) {
        if let Some(width) = self.preview.pdf.contents.drag_width.take() {
            self.update_state(move |state| state.pdf_strip_width = Some(width));
        }
    }

    /// 当前标签是否正在预览 PDF。
    pub(in crate::app) fn pdf_active(&self) -> bool {
        (self.editor.active()).is_some_and(|doc| self.preview.pdf.shows(doc.id))
    }

    /// 当前标签是否在左栏中显示着目录；目录和搜索框只在这时可以持有焦点。
    pub(in crate::app) fn pdf_contents_shown(&self) -> bool {
        self.pdf_active()
            && self.state.pdf_strip_outline
            && !self.state.pdf_thumbnails_hidden
            && self.preview.pdf.strip_fits()
    }

    /// 突出显示的条目：选中的条目，没有时为已经读到的最后一项，它被收起的上级挡住时为该上级。
    /// `rows` 是列出的条目。
    pub(crate) fn pdf_contents_highlight(&self, rows: &[usize]) -> Option<usize> {
        let contents = &self.preview.pdf.contents;
        if let Some(selected) = contents.selected.filter(|i| rows.contains(i)) {
            return Some(selected);
        }
        let marks = (contents.items.iter().zip(&contents.tops)).map(|(s, &top)| (s.line, top));
        let at = self.pdf_reached(marks)?;
        // 过滤后的列表中，前面的一行不一定是它的上级。
        if contents.filtering() {
            return rows.contains(&at).then_some(at);
        }
        rows.iter().rev().copied().find(|&i| i <= at)
    }

    /// 当前条目改变时把它所在的行滚动到可见；`row` 是它在列表中的行号，`height` 是行高。
    pub(crate) fn reveal_pdf_contents(&mut self, item: usize, row: usize, height: f32) {
        let pdf = &mut self.preview.pdf;
        if pdf.contents.revealed.replace(item) != Some(item) {
            let top = row as f32 * height;
            let lowest = (top + height - pdf.strip.h).max(0.0);
            pdf.strip_scroll = pdf.strip_scroll.max(lowest).min(top);
        }
    }

    /// 左栏改为显示目录（`outline` 为真）或缩略图，并记入状态文件。
    fn show_pdf_outline(&mut self, outline: bool) {
        if self.state.pdf_strip_outline == outline {
            return;
        }
        self.update_state(move |state| state.pdf_strip_outline = outline);
        // 两种模式的内容高度不同：切换后重新滚动到当前页或当前条目。
        let pdf = &mut self.preview.pdf;
        pdf.strip_scroll = 0.0;
        pdf.current = usize::MAX;
        pdf.contents.revealed = None;
        self.request_redraw();
    }

    /// 显示左栏、切换到目录并聚焦；左栏放不下时说明原因。
    pub(in crate::app) fn focus_pdf_outline(&mut self) {
        if !self.preview.pdf.strip_fits() {
            self.flash(winc_i18n::t!("preview-pdf-strip-no-room"));
            return;
        }
        if self.state.pdf_thumbnails_hidden {
            self.toggle_pdf_thumbnails();
        }
        self.show_pdf_outline(true);
        self.set_focus(Focus::PdfContents);
        self.request_redraw();
    }

    /// 正文滚动到第 `i` 个条目指向的位置；没有目标页时不动。
    fn jump_to_pdf_contents(&mut self, i: usize) {
        let contents = &self.preview.pdf.contents;
        let (page, top) = (contents.items[i].line, contents.tops[i]);
        self.scroll_pdf_to_place(page, top);
    }

    /// 处理点击左栏中的 `target`。
    pub(in crate::app) fn press_pdf_contents(&mut self, target: ContentsTarget) {
        match target {
            ContentsTarget::Thumbnails => self.show_pdf_outline(false),
            ContentsTarget::Outline => self.show_pdf_outline(true),
            ContentsTarget::Arrow(i) => self.preview.pdf.contents.toggle(i),
            ContentsTarget::Row(i) => {
                self.set_focus(Focus::PdfContents);
                self.jump_to_pdf_contents(i);
                self.preview.pdf.contents.selected = Some(i);
            }
            // 这两处需要指针的位置，见 `press_pdf_strip_edge` 和 `click_field`。
            ContentsTarget::Search | ContentsTarget::Edge => {}
        }
        self.request_redraw();
    }
}

#[cfg(test)]
impl PdfPreview {
    /// 测试中直接填入页面大小和目录，结束打开文件的线程：不依赖系统的 PDF 渲染器。
    pub(crate) fn fill_for_test(&mut self, pages: Vec<super::PageSize>, outline: &[OutlineItem]) {
        self.requests = None;
        self.generation += 1;
        self.reopening = false;
        self.pages = Some(Ok(pages.into()));
        self.outline = Some(outline.into());
        self.contents.set_items(outline);
    }
}
