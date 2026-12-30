//! PDF 预览中的链接：查找鼠标下的链接，点击时跳到所指的页，或用浏览器打开网址；以及供后退使用的
//! 阅读位置。

use std::collections::HashMap;
use std::path::PathBuf;

use cpui_render::Rect;
use winc_config::LinkTrust;
use winc_editor::Unsupported;
use winc_i18n::t;
use winc_preview::pdf::{Link, LinkTarget};

use super::text::DRAG_SLOP;
use super::{Place, place_at};
use crate::app::{AlertButton, App, Drag, NoticeKind, UserEvent};
use crate::system;

/// 各页的链接。
#[derive(Default)]
pub(crate) struct Links {
    /// 有链接的页（从 0 起）和其中的链接。
    pages: HashMap<usize, Vec<Link>>,
    /// 读出链接的 PDF 内容的 SHA-256。
    digest: [u8; 32],
    /// 左键按下处的链接和按下的位置；松开时鼠标没有移开才打开。
    pressed: Option<(LinkTarget, (f32, f32))>,
}

impl Links {
    /// 由内容的 SHA-256 为 `digest` 的 PDF 中读出的 `pages` 创建。
    pub(super) fn new(pages: HashMap<usize, Vec<Link>>, digest: [u8; 32]) -> Links {
        Links {
            pages,
            digest,
            pressed: None,
        }
    }
}

impl App {
    /// 窗口坐标 (`x`, `y`) 处的链接：所在的页（从 0 起）和页内的序号。重叠时取后画的一条。
    pub(in crate::app) fn pdf_link_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let pdf = &self.preview.pdf;
        if pdf.links.pages.is_empty() || !self.pdf_active() || !pdf.body().contains(x, y) {
            return None;
        }
        let (page, x, y) = pdf.page_at(x, y)?;
        let index = (pdf.links.pages.get(&page)?.iter()).rposition(|link| {
            let area = link.area;
            (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
        })?;
        Some((page, index))
    }

    /// 第 `page` 页上第 `index` 条链接的提示：窗口坐标里的位置，以及所指的页码或网址。
    pub(crate) fn pdf_link_tip(&self, page: usize, index: usize) -> Option<(Rect, String)> {
        let pdf = &self.preview.pdf;
        let link = pdf.links.pages.get(&page)?.get(index)?;
        let (rect, body) = (*pdf.current_rects()?.get(page)?, pdf.body());
        let area = link.area;
        let place = Rect::new(
            body.x + rect.x - pdf.scroll_x + area.left * rect.w,
            body.y + rect.y - pdf.scroll + area.top * rect.h,
            (area.right - area.left) * rect.w,
            (area.bottom - area.top) * rect.h,
        );
        let text = match &link.target {
            LinkTarget::Page(page, _) => t!("preview-pdf-link-page", page = page + 1),
            LinkTarget::Url(url) => url.clone(),
        };
        Some((place, text))
    }

    /// 在窗口坐标 (`x`, `y`) 处按下左键：`follow` 为真时记下该处的链接，等松开时打开。
    pub(super) fn press_pdf_link(&mut self, x: f32, y: f32, follow: bool) {
        let link = self.pdf_link_at(x, y).filter(|_| follow);
        let links = &mut self.preview.pdf.links;
        links.pressed = (link.and_then(|(page, index)| links.pages.get(&page)?.get(index)))
            .map(|link| (link.target.clone(), (x, y)));
    }

    /// 松开左键：按下时在链接上，并且没有拖动选字时打开链接。
    pub(in crate::app) fn release_pdf_link(&mut self) {
        let Some((target, (from_x, from_y))) = self.preview.pdf.links.pressed.take() else {
            return;
        };
        let (x, y) = self.pointer.mouse;
        if self.pointer.drag != Drag::PdfText || (from_x - x).hypot(from_y - y) > DRAG_SLOP {
            return;
        }
        self.preview.pdf.text.selection = None;
        // 打开后紧接着的单击不与这一次算作双击：鼠标下方已经是别的内容。
        self.pointer.last_click = None;
        match target {
            LinkTarget::Page(page, top) => {
                let from = self.pdf_reading();
                self.preview.pdf.contents.selected = None;
                self.scroll_pdf_to_place(page, top.unwrap_or(0.0));
                if let (Some(from), Some(to)) = (from, self.pdf_reading()) {
                    self.record_pdf_jump(from, to);
                }
            }
            LinkTarget::Url(url) => self.ask_pdf_url(url),
        }
    }

    /// 打开当前文档中的网址 `url`，先确认；设置中关闭了确认、对该文档选过不再询问，或者网址本来
    /// 就不能打开时不询问。
    fn ask_pdf_url(&mut self, url: String) {
        let path = self.editor.active().and_then(|doc| doc.path.clone());
        // LaTeX 分栏中的 PDF 每次编译后内容都不同，按源文件记；其他 PDF 按内容记。
        let trust = match self.latex_pdf() {
            Some(_) => LinkTrust::Always,
            None => LinkTrust::Content(self.preview.pdf.links.digest),
        };
        let trusted = (path.as_ref())
            .and_then(|path| self.state.place_of(path))
            .is_some_and(|place| place.opens_links == Some(trust));
        if trusted || self.config.pdf_confirm_links == Some(false) || !system::openable_url(&url) {
            self.open_pdf_url(&url, None);
            return;
        }
        let buttons = vec![
            AlertButton::new(t!("preview-pdf-link-open")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        let never = (path.is_some()).then(|| (t!("preview-pdf-link-never-ask"), false));
        let detail = url.clone();
        let message = t!("preview-pdf-link-confirm");
        self.show_alert(message, &detail, buttons, never, move |index, never| {
            let trusted = path.clone().filter(|_| never).map(|path| (path, trust));
            (index == 0).then(|| UserEvent::OpenPdfLink(url.clone(), trusted))
        });
    }

    /// 打开 PDF 中的网址 `url`；`trusted` 为以后不再询问的文档。
    pub(in crate::app) fn open_pdf_url(
        &mut self,
        url: &str,
        trusted: Option<(PathBuf, LinkTrust)>,
    ) {
        if let Some((path, trust)) = trusted {
            self.update_state(move |state| {
                state.set_place(&path, |place| place.opens_links = Some(trust));
            });
        }
        if let Err(e) = system::open_url(url) {
            self.notify(
                NoticeKind::Error,
                t!("preview-markdown-link-open-failed", error = e.to_string()),
            );
        }
    }

    /// 当前标签的 PDF 此刻的阅读位置；没有显示、还没有排版，或正要回到其他位置时为 `None`。
    pub(in crate::app) fn pdf_reading(&self) -> Option<Place> {
        let pdf = &self.preview.pdf;
        let shown = pdf.height > 0.0 && pdf.body().w > 0.0 && pdf.restore.is_none();
        (shown && self.pdf_is_of_active_tab())
            .then(|| place_at(&pdf.current_rects()?, pdf.scroll))
            .flatten()
    }

    /// 打开的 PDF 是否属于当前标签；刚切换标签时还是上一个标签的。
    fn pdf_is_of_active_tab(&self) -> bool {
        let shown = self.preview.pdf.doc.map(|(id, _)| id);
        shown.is_some() && shown == self.editor.active().map(|d| d.id)
    }

    /// 后退、前进时让当前标签的 PDF 回到阅读位置 `place`；还没有打开或排版时，等排版后再回到该处。
    pub(in crate::app) fn return_to_pdf(&mut self, place: Place) {
        if self.pdf_reading().is_some() {
            let rects = self.preview.pdf.current_rects();
            if let Some(rect) = rects.and_then(|rects| rects.get(place.0).copied()) {
                self.scroll_pdf_to(rect.y + place.1 * rect.h);
            }
        } else if self.pdf_is_of_active_tab() {
            self.preview.pdf.restore = Some(place);
        } else if let Some(doc) = self.editor.active() {
            let path = match &doc.unsupported {
                Some(kind) if Unsupported::reads_as_pages(kind) => doc.path.clone(),
                _ => self.latex_pdf().map(|(_, path, _)| path.to_path_buf()),
            };
            if let Some(path) = path {
                self.preview.pdf.places.insert(path, place);
            }
        }
    }
}

#[cfg(test)]
impl super::PdfPreview {
    /// 测试中直接填入各页的链接。
    pub(crate) fn fill_links_for_test(
        &mut self,
        pages: HashMap<usize, Vec<Link>>,
        digest: [u8; 32],
    ) {
        self.links = Links::new(pages, digest);
    }
}
