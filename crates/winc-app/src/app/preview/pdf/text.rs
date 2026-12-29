//! PDF 预览中的选字和复制：在单独的线程上分批读取各页的文字，选区画在页面的位图之上。
//!
//! 位置以（页，页内的字符偏移）表示，偏移见 [`PageText`]。文字按需读取：显示的页、选区和查找涉及的
//! 页。系统的渲染器不提供文字的平台上，以及预览 PPTX 时，本模块的功能都不启用。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Weak, mpsc};

use winc_editor::{COPY_LIMIT, PreviewMode, Unsupported};
use winc_i18n::t;
use winc_preview::pdf::{Area, PageText, TextSource};
use winit::keyboard::{Key, NamedKey};

use super::PdfPreview;
#[cfg(any(target_os = "macos", target_os = "linux", test))]
use crate::app::selected::Picked;
use crate::app::{App, Drag, Focus};

/// 一次读取的页数：启动进程的耗时与读取几十页相当。
const BATCH: usize = 50;

/// 按下后移动超过该距离（逻辑像素）才算拖动。
pub(super) const DRAG_SLOP: f32 = 4.0;

/// 文字中的位置：页（从 0 起）和页内的字符偏移。
pub(crate) type At = (usize, usize);

/// 各页的文字和选区。
#[derive(Default)]
pub(crate) struct Text {
    /// 是否可以读取文字：选字、复制和查找在这时才启用。
    pub(super) enabled: bool,
    /// 分栏时最近一次点击是否在 PDF 上：复制、全选和查找作用于 PDF。
    pub(crate) focused: bool,
    /// 选区的（起点，终点），终点可以在起点之前；两者相同时没有选中文字。
    pub(crate) selection: Option<(At, At)>,
    /// 双击、三击开始拖动时的（连击次数，按下处选中的范围）：拖动时按词、按行扩展。
    unit: Option<(u8, (At, At))>,
    /// 已经读出的页；读取失败的页没有文字。
    pages: HashMap<usize, PageText>,
    /// 文档的页数。
    count: usize,
    /// 已经请求的批。
    asked: HashSet<usize>,
    /// 随这份文字一起丢弃，读取线程据此跳过还在排队的批。
    alive: Arc<()>,
    /// 向读取线程发请求；丢弃时线程结束。
    requests: Option<mpsc::Sender<Range<usize>>>,
    /// 读取失败的页，以及最近一次失败的原因。
    failed: HashSet<usize>,
    error: Option<String>,
}

/// 依次用 `read` 读取 `queue` 中的各批，直到发送端丢弃，或 `alive` 所指的文字已经丢弃：排队的批不再
/// 有用。
fn read_batches(
    queue: &mpsc::Receiver<Range<usize>>,
    alive: &Weak<()>,
    mut read: impl FnMut(Range<usize>),
) {
    for pages in queue {
        if alive.strong_count() == 0 {
            return;
        }
        read(pages);
    }
}

impl Text {
    /// 丢弃文字和选区，准备读取新的内容；键盘的作用对象不变。
    pub(super) fn clear(&mut self) {
        *self = Text {
            enabled: self.enabled,
            focused: self.focused,
            ..Text::default()
        };
    }

    /// 启动读取线程，从 `source` 读取 `count` 页文档的文字，每批的结果交给 `done`。选区保留：从源码
    /// 跳来时，要选中的文字在文档打开之前就已设好。
    pub(super) fn start(
        &mut self,
        source: Option<TextSource>,
        count: usize,
        done: impl Fn(Range<usize>, Result<Vec<PageText>, String>) + Send + 'static,
    ) {
        let selection = self.selection;
        self.clear();
        self.selection = selection;
        self.enabled = source.is_some();
        self.count = count;
        let Some(source) = source else {
            return;
        };
        let (requests, queue) = mpsc::channel::<Range<usize>>();
        let alive = Arc::downgrade(&self.alive);
        let spawned = std::thread::Builder::new()
            .name("winc-pdf-text".to_owned())
            .spawn(move || {
                read_batches(&queue, &alive, |pages| {
                    done(pages.clone(), source.read(pages));
                });
            });
        self.enabled = spawned.is_ok();
        self.requests = Some(requests);
    }

    /// 收下 `pages` 各页的读取结果。
    pub(super) fn receive(&mut self, pages: Range<usize>, read: Result<Vec<PageText>, String>) {
        let texts = read.unwrap_or_else(|reason| {
            self.error = Some(reason);
            self.failed.extend(pages.clone());
            pages.clone().map(|_| PageText::default()).collect()
        });
        self.pages.extend(pages.zip(texts));
    }

    /// 请求第 `page` 页所在的一批，已经请求过时不做任何事。
    pub(crate) fn request(&mut self, page: usize) {
        let batch = page / BATCH;
        if self.asked.insert(batch)
            && let Some(requests) = &self.requests
        {
            let first = batch * BATCH;
            let _ = requests.send(first..(first + BATCH).min(self.count));
        }
    }

    /// 第 `page` 页的文字；尚未读出时为 `None`，并请求它所在的一批。
    pub(super) fn page(&mut self, page: usize) -> Option<&PageText> {
        self.request(page);
        self.pages.get(&page)
    }

    /// 选中的范围，起点在前；没有选中文字时为 `None`。
    pub(crate) fn range(&self) -> Option<(At, At)> {
        let (a, b) = self.selection.filter(|(a, b)| a != b)?;
        Some((a.min(b), a.max(b)))
    }

    /// 范围 `from..to` 中有页读取失败时，返回失败的原因。
    pub(super) fn failure(&self, (from, to): (At, At)) -> Option<&str> {
        let failed = self
            .failed
            .iter()
            .any(|page| (from.0..=to.0).contains(page));
        self.error.as_deref().filter(|_| failed)
    }

    /// 整个文档的范围。
    pub(super) fn whole(&self) -> (At, At) {
        ((0, 0), (self.count.saturating_sub(1), usize::MAX))
    }

    /// 读出的页是否都没有文字。
    pub(super) fn is_blank(&self) -> bool {
        self.pages.values().all(PageText::is_empty)
    }

    /// 选区涉及的页是否都已读出。
    fn is_read(&self, (from, to): (At, At)) -> bool {
        (from.0..=to.0).all(|page| self.pages.contains_key(&page))
    }

    /// 范围 `from..to` 中的文字，页与页之间换行；`join` 为假时按页面上的行换行。涉及的页还没有都
    /// 读出时为 `None`。
    pub(super) fn slice(&self, (from, to): (At, At), join: bool) -> Option<String> {
        let mut text = String::new();
        for page in from.0..=to.0 {
            let start = if page == from.0 { from.1 } else { 0 };
            let end = if page == to.0 { to.1 } else { usize::MAX };
            let part = self.pages.get(&page)?;
            let part = match join {
                true => part.slice(start..end).to_owned(),
                false => part.slice_lines(start..end),
            };
            if !text.is_empty() && !part.is_empty() {
                text.push('\n');
            }
            text.push_str(&part);
        }
        Some(text)
    }

    /// 范围 `from..to` 在第 `page` 页上覆盖的区域。
    pub(crate) fn areas(&self, (from, to): (At, At), page: usize) -> Vec<Area> {
        if !(from.0..=to.0).contains(&page) {
            return Vec::new();
        }
        let start = if page == from.0 { from.1 } else { 0 };
        let end = if page == to.0 { to.1 } else { usize::MAX };
        (self.pages.get(&page)).map_or_else(Vec::new, |text| text.areas(start..end))
    }

    /// 连击 `count` 次时位置 `at` 处选中的范围：双击为词，三击为行；单击时为 `None`。
    fn unit(&self, (page, at): At, count: u8) -> Option<(At, At)> {
        let text = self.pages.get(&page)?;
        let (from, to) = match count {
            2 => winc_core::movement::word_at(&ropey::Rope::from_str(text.text()), at),
            3 => {
                let line = text.line_at(at);
                (line.start, line.end)
            }
            _ => return None,
        };
        Some(((page, from), (page, to)))
    }
}

impl PdfPreview {
    /// 离窗口坐标 (`x`, `y`) 最近的文字位置；那一页还没有读出时为 `None`。
    fn text_at(&mut self, x: f32, y: f32) -> Option<At> {
        let body = self.body();
        let (cx, cy) = (x - body.x + self.scroll_x, y - body.y + self.scroll);
        let rects = self.current_rects()?;
        let page = rects.partition_point(|r| r.y <= cy).saturating_sub(1);
        let rect = rects.get(page)?;
        let text = self.text.page(page)?;
        Some((
            page,
            text.offset_at((cx - rect.x) / rect.w, (cy - rect.y) / rect.h),
        ))
    }

    /// 窗口坐标 (`x`, `y`) 处的字符：所在页的文字和页内的偏移。不在文字上，或那一页还没有读出时为
    /// `None`。
    pub(in crate::app) fn char_at(&self, x: f32, y: f32) -> Option<(&str, usize)> {
        let (page, x, y) = self.page_at(x, y)?;
        let text = self.text.pages.get(&page)?;
        Some((text.text(), text.char_at(x, y)?))
    }
}

impl App {
    /// 是否只显示 PDF，没有在旁边显示源码。
    pub(super) fn pdf_alone(&self) -> bool {
        self.editor.active().is_some_and(|d| {
            (d.unsupported.as_ref()).is_some_and(Unsupported::reads_as_pages)
                || d.preview_mode() == PreviewMode::Preview
        })
    }

    /// 查找是否作用于 PDF 的文字：只显示 PDF，或分栏时最近一次点击在 PDF 上。
    pub(crate) fn pdf_find_subject(&self) -> bool {
        let text = &self.preview.pdf.text;
        self.pdf_active() && text.enabled && (text.focused || self.pdf_alone())
    }

    /// 复制和全选是否作用于 PDF 的文字。
    pub(in crate::app) fn pdf_text_focused(&self) -> bool {
        self.focus == Focus::Editor && self.pdf_find_subject()
    }

    /// 窗口坐标 (`x`, `y`) 是否在可以选字的 PDF 正文区域内。
    pub(in crate::app) fn on_pdf_text(&self, x: f32, y: f32) -> bool {
        let pdf = &self.preview.pdf;
        self.pdf_active() && pdf.text.enabled && pdf.body().contains(x, y)
    }

    /// 窗口坐标 (`x`, `y`) 是否在 PDF 的文字上。
    pub(in crate::app) fn over_pdf_words(&self, x: f32, y: f32) -> bool {
        let pdf = &self.preview.pdf;
        self.on_pdf_text(x, y)
            && (pdf.page_at(x, y)).is_some_and(|(page, fx, fy)| {
                (pdf.text.pages.get(&page)).is_some_and(|text| text.is_over_text(fx, fy))
            })
    }

    /// 在 PDF 正文上第 `count` 次连续按下：开始选字，双击选中词、三击选中行，按住 `⇧` 时扩展
    /// 选区。
    pub(in crate::app) fn press_pdf_text(&mut self, x: f32, y: f32, count: u8) {
        self.set_focus(Focus::Editor);
        let shift = self.pointer.modifiers.shift_key();
        self.press_pdf_link(x, y, count == 1 && !shift);
        let at = self.preview.pdf.text_at(x, y);
        let text = &mut self.preview.pdf.text;
        text.focused = true;
        let unit = at.and_then(|at| text.unit(at, count));
        text.unit = unit.map(|range| (count, range));
        text.selection = match (text.selection, at) {
            _ if unit.is_some() => unit,
            (Some((anchor, _)), Some(at)) if shift => Some((anchor, at)),
            _ => at.map(|at| (at, at)),
        };
        self.pointer.drag = Drag::PdfText;
        self.request_redraw();
    }

    /// 拖动选字到窗口坐标 (`x`, `y`)；在正文区域上方或下方时随之滚动。
    pub(in crate::app) fn drag_pdf_text(&mut self, x: f32, y: f32) {
        let body = self.preview.pdf.body();
        let outside = (y - body.bottom()).max(0.0) + (y - body.y).min(0.0);
        if outside == 0.0 {
            self.pointer.drag_scrolled_at = None;
        } else {
            let line = self.fonts.line_height;
            let step = self.drag_scroll_lines(outside.abs() / line) * line;
            self.scroll_pdf(-step.copysign(outside));
        }
        let y = y.clamp(body.y, (body.bottom() - 1.0).max(body.y));
        let Some(at) = self.preview.pdf.text_at(x, y) else {
            return;
        };
        let text = &mut self.preview.pdf.text;
        let anchor = text.selection.map_or(at, |(anchor, _)| anchor);
        text.selection = Some(match text.unit {
            Some((count, (start, end))) => {
                let here = text.unit(at, count).unwrap_or((at, at));
                if here.0 < start {
                    (end, here.0)
                } else {
                    (start, here.1.max(end))
                }
            }
            None => (anchor, at),
        });
        // 页面读取失败，或整个文档没有文字时说明原因；单击时的轻微抖动不算拖动。
        let reason = match text.failure((at, at)) {
            Some(reason) => Some(reason.to_owned()),
            None => (text.is_read(text.whole()) && text.is_blank())
                .then(|| t!("preview-pdf-no-text").to_owned()),
        };
        let moved = (self.pointer.last_click.as_ref())
            .is_some_and(|press| (press.x - x).hypot(press.y - y) > DRAG_SLOP);
        if let Some(reason) = reason.filter(|_| moved) {
            self.flash(reason);
        }
        self.request_redraw();
    }

    /// 是否正在拖动选字，并且指针在正文区域之外、该方向仍可滚动。
    pub(in crate::app) fn pdf_drag_autoscrolling(&self) -> bool {
        let (pdf, y) = (&self.preview.pdf, self.pointer.mouse.1);
        let body = pdf.body();
        self.pointer.drag == Drag::PdfText
            && (y < body.y && pdf.scroll > 0.0
                || y > body.bottom() && pdf.scroll < pdf.max_scroll())
    }

    /// 右键点在 PDF 的正文上时返回 `true`：键盘改为作用于 PDF，点在选区之外时取消选区。
    pub(in crate::app) fn pdf_context_target(&mut self, x: f32, y: f32) -> bool {
        if !self.on_pdf_text(x, y) {
            return false;
        }
        self.set_focus(Focus::Editor);
        let at = self.preview.pdf.text_at(x, y);
        let text = &mut self.preview.pdf.text;
        text.focused = true;
        let inside = (text.range().zip(at)).is_some_and(|((a, b), at)| (a..=b).contains(&at));
        if !inside {
            text.selection = None;
        }
        self.request_redraw();
        true
    }

    /// 选中整个 PDF 的文字，并读取还没有读出的页。
    pub(in crate::app) fn select_all_pdf(&mut self) {
        let text = &mut self.preview.pdf.text;
        for page in (0..text.count).step_by(BATCH) {
            text.request(page);
        }
        text.selection = Some(text.whole());
        self.request_redraw();
    }

    /// PDF 中选区的标识；没有选中文字，或文字还没有读出时为 [`Picked::Nothing`]。
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(in crate::app) fn picked_pdf(&self) -> Picked {
        let pdf = &self.preview.pdf;
        let range = pdf.text.range().filter(|&range| pdf.text.is_read(range));
        match (pdf.doc, range) {
            (Some((id, _)), Some((from, to))) => Picked::Pdf {
                id,
                generation: pdf.generation,
                from,
                to,
            },
            _ => Picked::Nothing,
        }
    }

    /// 返回 PDF 中选中的文字，按设置合并段落内的换行；没有选中，或涉及的页还没有都读出时返回
    /// `None`。
    pub(in crate::app) fn pdf_selected_text(&self) -> Option<String> {
        let text = &self.preview.pdf.text;
        text.slice(text.range()?, self.config.pdf_join_lines != Some(false))
    }

    /// 复制 PDF 中选中的文字；文字还没有读出、读取失败或没有文字时说明原因。
    pub(in crate::app) fn copy_pdf_text(&mut self) {
        let text = &self.preview.pdf.text;
        let Some(range) = text.range() else {
            return;
        };
        let failure = text.failure(range).map(str::to_owned);
        if !text.is_read(range) {
            self.flash(t!("preview-pdf-text-loading"));
            return;
        }
        let text = self.pdf_selected_text().unwrap_or_default();
        if text.len() as u64 > COPY_LIMIT {
            self.flash(t!(
                "editor-selection-too-large-to-copy",
                size = COPY_LIMIT >> 20
            ));
        } else if text.is_empty() {
            self.flash(failure.unwrap_or_else(|| t!("preview-pdf-no-text").to_owned()));
        } else {
            self.set_clipboard(text, false);
            // 有的页读取失败时，复制的内容可能不完整。
            self.flash(failure.unwrap_or_else(|| t!("editor-selection-copied").to_owned()));
        }
    }

    /// 分栏时 PDF 持有键盘，按下的 `key` 是输入文字的键：键盘交还左侧的源码。
    pub(super) fn pdf_yields_typing(&mut self, key: &Key) {
        let typing = matches!(key, Key::Character(c) if c != " ")
            || matches!(
                key,
                Key::Named(
                    NamedKey::Enter | NamedKey::Backspace | NamedKey::Delete | NamedKey::Tab
                )
            );
        if typing {
            self.return_keyboard_from_pdf();
        }
    }

    /// 文字输入或粘贴到分栏左侧的源码：PDF 持有键盘时交还源码。
    pub(in crate::app) fn return_keyboard_from_pdf(&mut self) {
        if !self.pdf_alone() {
            self.preview.pdf.text.focused = false;
        }
    }
}

#[cfg(test)]
impl PdfPreview {
    /// 测试中直接填入各页的文字：不运行 poppler-utils。
    pub(crate) fn fill_text_for_test(&mut self, pages: Vec<PageText>) {
        self.text.start(None, pages.len(), |_, _| {});
        self.text.enabled = true;
        self.text.receive(0..pages.len(), Ok(pages));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文字丢弃后，还在排队的批不再读取。
    #[test]
    fn queued_batches_are_dropped_with_the_text() {
        let (requests, queue) = mpsc::channel();
        for batch in 0..3 {
            requests.send(batch..batch + 1).unwrap();
        }
        let mut text = Some((Arc::new(()), requests));
        let alive = Arc::downgrade(&text.as_ref().unwrap().0);
        let mut read = Vec::new();
        read_batches(&queue, &alive, |pages| {
            read.push(pages.start);
            text = None;
        });
        assert_eq!(read, [0]);
    }
}
