//! PDF 预览中的查找：在各页的文字里查找，供查找条使用。
//!
//! 与文本查找共用查找条的查询与选项（区分大小写、全字、正则）。从当前页开始逐页查找，到末尾后从头
//! 继续；用到的页还没有读出时先请求，读出后接着查。跳到的匹配同时成为选区，下一次查找从选区开始。
//! 每帧按时间片推进，与表格的查找相同。

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use winc_editor::{MAX_MATCHES, TextSearch};
use winc_i18n::t;

use super::{At, Text};
use crate::app::{App, ScrollTarget};

/// 一次查找所依据的文档与条件；变化时从头查找。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    /// 打开的序号，文件重新打开后不同。
    generation: u64,
    query: String,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
}

/// PDF 查找的状态。
#[derive(Default)]
pub(crate) struct PdfSearch {
    key: Option<Key>,
    /// 按条件编译好的匹配器；查询为空或正则有误时为 `None`。
    matcher: Option<TextSearch>,
    /// 查询是否无法编译。
    invalid: bool,
    /// 匹配的（页，起点，终点），按位置排列。
    matches: Vec<(usize, usize, usize)>,
    /// 当前匹配在 `matches` 中的下标。
    current: Option<usize>,
    /// 开始查找的页、已经查过的页数和总页数。
    first: usize,
    searched: usize,
    count: usize,
    /// 查找还没有到达时等待执行的跳转：（起点，是否反向）。
    pending: Option<(At, bool)>,
    /// 匹配数已达到上限，不再继续查找。
    capped: bool,
    /// 下一页的文字还没有读出，等读取线程送回后再继续。
    waiting: bool,
}

impl PdfSearch {
    /// 是否已经查完。
    fn is_complete(&self) -> bool {
        self.matcher.is_none() || self.capped || self.searched >= self.count
    }

    /// 是否有等待执行的跳转。
    fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 第 `page` 页上的匹配：（起点，终点，是否为当前匹配）。
    pub(crate) fn on_page(&self, page: usize) -> impl Iterator<Item = (usize, usize, bool)> {
        let first = self.matches.partition_point(|m| m.0 < page);
        (self.matches[first..].iter().enumerate())
            .take_while(move |(_, m)| m.0 == page)
            .map(move |(i, m)| (m.1, m.2, self.current == Some(first + i)))
    }

    /// 条件变为 `key`：重新编译，从第 `first` 页开始查找共 `count` 页的文档。
    fn reset(&mut self, key: Key, first: usize, count: usize) {
        *self = PdfSearch {
            first,
            count,
            ..PdfSearch::default()
        };
        if !key.query.is_empty() {
            let matcher =
                TextSearch::new(&key.query, key.case_sensitive, key.whole_word, key.regex);
            self.invalid = matcher.is_err();
            self.matcher = matcher.ok();
        }
        self.key = Some(key);
    }

    /// 在 `text` 中继续查找，最多耗时 `slice`；遇到还没有读出的页时请求并停下。
    fn scan(&mut self, text: &mut Text, slice: Duration) {
        let started = Instant::now();
        self.waiting = false;
        while !self.is_complete() && started.elapsed() < slice {
            let page = (self.first + self.searched) % self.count;
            let Some(content) = text.page(page) else {
                self.waiting = true;
                return;
            };
            let content = content.search_text();
            let (mut found, mut byte, mut chars) = (Vec::new(), 0, 0);
            let room = MAX_MATCHES - self.matches.len();
            if let Some(matcher) = &self.matcher {
                matcher.visit(&content, |start, end| {
                    chars += content[byte..start].chars().count();
                    let to = chars + content[start..end].chars().count();
                    found.push((page, chars, to));
                    (byte, chars) = (end, to);
                    match found.len() < room {
                        true => ControlFlow::Continue(()),
                        false => ControlFlow::Break(()),
                    }
                });
            }
            self.capped = found.len() == room;
            self.searched += 1;
            // 绕回开头后查到的页排在已有的匹配之前。
            let at = self.matches.partition_point(|m| m.0 < page);
            if let Some(current) = self.current.as_mut().filter(|current| **current >= at) {
                *current += found.len();
            }
            self.matches.splice(at..at, found);
        }
    }

    /// 从第 `from` 页到第 `to` 页（到末尾后从头继续；`round` 为真时至少绕一圈）是否都已查过。
    fn covers(&self, from: usize, to: usize, round: bool) -> bool {
        let start = (from + self.count - self.first) % self.count;
        let pages = if round {
            self.count
        } else {
            (to + self.count - from) % self.count + 1
        };
        start + pages <= self.searched || self.searched >= self.count || self.capped
    }

    /// 返回从 `pos` 起的下一处匹配（`backwards` 时为上一处）并设为当前匹配，到一端后绕回；中间
    /// 有还没有查过的页时返回 `None`。
    fn next_from(&mut self, pos: At, backwards: bool) -> Option<(usize, usize, usize)> {
        if self.matches.is_empty() {
            return None;
        }
        let i = self.matches.partition_point(|m| (m.0, m.1) < pos);
        let (index, round) = match backwards {
            false if i < self.matches.len() => (i, false),
            false => (0, self.matches[0].0 == pos.0),
            true if i > 0 => (i - 1, false),
            true => (self.matches.len() - 1, true),
        };
        let found = self.matches[index];
        let covered = match backwards {
            false => self.covers(pos.0, found.0, round),
            true => self.covers(found.0, pos.0, round),
        };
        if !covered {
            return None;
        }
        self.current = Some(index);
        Some(found)
    }
}

impl App {
    /// 查找条正开着，并且查找作用于 PDF。
    pub(crate) fn pdf_find_active(&self) -> bool {
        self.bars.find.open && self.pdf_find_subject()
    }

    /// 是否应当推进 PDF 的查找，而不是文本查找。
    pub(in crate::app) fn pdf_find_due(&self) -> bool {
        self.pdf_find_subject() && (self.bars.find.open || self.preview.pdf.search.has_pending())
    }

    /// PDF 查找是否要求马上绘制下一帧：还没有查完，并且不在等待读取文字或重新打开文件。
    pub(in crate::app) fn pdf_find_scanning(&self) -> bool {
        let pdf = &self.preview.pdf;
        let ready = !pdf.reopening && !pdf.search.waiting;
        self.pdf_find_due() && ready && !pdf.search.is_complete()
    }

    /// 查找条显示的计数：匹配数、当前匹配的序号、是否仍在查找、计数是否为下限、查询是否有误；
    /// 查找不作用于 PDF 时为 `None`。
    pub(crate) fn pdf_find_count(&self) -> Option<(usize, Option<usize>, bool, bool, bool)> {
        let (search, text) = (&self.preview.pdf.search, &self.preview.pdf.text);
        self.pdf_find_active().then(|| {
            // 有的页读取失败时，查到的只是一部分。
            let partial = search.capped || text.failure(text.whole()).is_some();
            let current = search.current;
            let searching = !search.is_complete();
            (
                search.matches.len(),
                current,
                searching,
                partial,
                search.invalid,
            )
        })
    }

    /// 查找的起点：选区的起点，没有选区时为当前页的开头。
    fn pdf_find_start(&self) -> At {
        let pdf = &self.preview.pdf;
        let page = pdf.page.map_or(0, |(page, _)| page);
        pdf.text.range().map_or((page, 0), |(from, _)| from)
    }

    /// 用查找条当前的条件推进查找，最多耗时 `slice`；文件重新打开后重新查找，不滚动。
    pub(in crate::app) fn update_pdf_search(&mut self, slice: Duration) {
        let first = self.pdf_find_start().0;
        let (pdf, bar) = (&mut self.preview.pdf, &self.bars.search);
        // 重新打开期间文字已经丢弃，等新的内容打开后再查。
        let Some(Ok(pages)) = pdf.pages.as_ref().filter(|_| !pdf.reopening) else {
            return;
        };
        let key = Key {
            generation: pdf.generation,
            query: bar.query.clone(),
            case_sensitive: bar.case_sensitive,
            whole_word: bar.whole_word,
            regex: bar.regex,
        };
        if pdf.search.key.as_ref() != Some(&key) {
            pdf.search
                .reset(key, first.min(pages.len() - 1), pages.len());
        }
        let before = pdf.search.is_complete();
        pdf.search.scan(&mut pdf.text, slice);
        if before || !pdf.search.is_complete() || !pdf.search.matches.is_empty() {
            return;
        }
        // 查完没有结果：区分没有匹配、读取失败和没有文字的 PDF。
        let whole = pdf.text.whole();
        if let Some(reason) = pdf.text.failure(whole).map(str::to_owned) {
            self.flash(reason);
        } else if pdf.text.is_blank() {
            self.flash(t!("preview-pdf-no-text"));
        }
    }

    /// 查找内容改变后跳到选区处或其后的第一处匹配。
    pub(in crate::app) fn pdf_search_changed(&mut self) {
        let start = self.pdf_find_start();
        self.jump_in_pdf(start, false);
    }

    /// 跳到选区之后的下一处匹配，`backwards` 为真时跳到上一处。
    pub(in crate::app) fn pdf_find_step(&mut self, backwards: bool) {
        let (page, at) = self.pdf_find_start();
        // 选区就是当前匹配时从它的下一个字符开始，离开这一处。
        let search = &self.preview.pdf.search;
        let current = search.current.and_then(|i| search.matches.get(i));
        let leaves = !backwards && current.is_some_and(|m| (m.0, m.1) == (page, at));
        self.jump_in_pdf((page, at + usize::from(leaves)), backwards);
    }

    /// 跳到从 `pos` 起的下一处匹配；还没有查到时记下，查到后再跳。
    fn jump_in_pdf(&mut self, pos: At, backwards: bool) {
        self.update_pdf_search(winc_editor::FIRST_SEARCH_SLICE);
        self.preview.pdf.search.pending = Some((pos, backwards));
        self.resolve_pdf_jump();
        self.request_redraw();
    }

    /// 执行等待的跳转：已经查到时选中匹配并滚动到可见，查完仍没有时放弃。
    fn resolve_pdf_jump(&mut self) {
        // 重新打开期间的结果属于原来的内容。
        if self.preview.pdf.reopening {
            return;
        }
        let search = &mut self.preview.pdf.search;
        let Some((pos, backwards)) = search.pending else {
            return;
        };
        let found = search.next_from(pos, backwards);
        if found.is_some() || search.is_complete() {
            search.pending = None;
        }
        if let Some((page, from, to)) = found {
            self.preview.pdf.text.selection = Some(((page, from), (page, to)));
            self.reveal_pdf_text((page, from), (page, to));
        }
    }

    /// 每帧绘制之前推进查找，并执行等待的跳转。
    pub(in crate::app) fn advance_pdf_search(&mut self) {
        self.close_replace_row();
        self.update_pdf_search(winc_editor::SEARCH_SLICE);
        self.resolve_pdf_jump();
    }

    /// 滚动正文使 `from..to`（在同一页上）可见：已经可见并且没有被查找条遮住时不滚动，否则滚动到
    /// 距视口上沿三分之一处。放大后横向同样滚动到可见。
    fn reveal_pdf_text(&mut self, from: At, to: At) {
        let pdf = &mut self.preview.pdf;
        pdf.contents.selected = None;
        let Some(rect) = (pdf.current_rects()).and_then(|rects| rects.get(from.0).copied()) else {
            return;
        };
        let Some(area) = pdf.text.areas((from, to), from.0).first().copied() else {
            return;
        };
        let body = pdf.body();
        let (left, right) = (rect.x + area.left * rect.w, rect.x + area.right * rect.w);
        if left < pdf.scroll_x || right > pdf.scroll_x + body.w {
            let most = (pdf.width - body.w).max(0.0);
            pdf.scroll_x = ((left + right - body.w) / 2.0).clamp(0.0, most);
        }
        let (top, bottom) = (rect.y + area.top * rect.h, rect.y + area.bottom * rect.h);
        let bar = self.layout.search;
        let covered = bar.h > 0.0 && body.x + right - pdf.scroll_x > bar.x;
        let hidden = if covered {
            (bar.bottom() - body.y).max(0.0)
        } else {
            0.0
        };
        if top < pdf.scroll + hidden || bottom > pdf.scroll + body.h {
            self.glide_pane_to(ScrollTarget::Pdf, top - body.h / 3.0);
        }
    }

    /// 选中的文字用作查找内容的预填；跨行或过长时返回 `None`。
    pub(in crate::app) fn pdf_search_seed(&self) -> Option<String> {
        let text = &self.preview.pdf.text;
        // 查找在合并后的文字上进行。
        let text = text.slice(text.range()?, true)?;
        let usable = !text.is_empty() && !text.contains('\n') && text.chars().count() < 200;
        usable.then_some(text)
    }
}
