//! PDF 各页的文字和位置：解析 `pdftotext -bbox-layout` 的输出，供选字、复制和查找使用。
//!
//! 一页的文字接成一个字符串，块与块之间换行。块内的换行是排版产生的：前一行已经排满时与下一行
//! 相连，没有排满、下一行又放得下时是作者的换行，予以保留（见 [`breaks_after`]）。复制和查找使用
//! 同一份文字，位置都是页内的字符偏移。
//!
//! 输出中只有词的外框，中文的一个「词」可能是一整句，词内各字的位置按字的宽窄估计。

use std::ops::Range;

use super::PageSize;

/// 一页的文字。
#[derive(Debug, Default)]
pub struct PageText {
    text: String,
    /// `text` 的字符数。
    len: usize,
    /// 各块的外框和所含的行（[`PageText::lines`] 的下标）。
    blocks: Vec<(Area, Range<usize>)>,
    /// 各行的外框和所含的词（[`PageText::words`] 的下标）。
    lines: Vec<(Area, Range<usize>)>,
    /// 各词，按阅读顺序排列。
    words: Vec<Word>,
    /// 与下一行相连时去掉了末尾连字符的各行（[`PageText::lines`] 的下标），从小到大排列。
    hyphens: Vec<usize>,
}

/// 一个词。
#[derive(Debug)]
struct Word {
    area: Area,
    /// 在页中的字符范围。
    chars: Range<usize>,
    /// 在页的文字中的字节范围：选区每帧都要取词的文字，按字符数需要从页首数起。
    bytes: Range<usize>,
    /// 是否为竖排或旋转的文字：不分配各字的位置，整个词一起选中。
    upright: bool,
}

/// 页面上的一块区域：左、上、右、下，以页宽和页高的比例表示。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// 左边。
    pub left: f32,
    /// 上边。
    pub top: f32,
    /// 右边。
    pub right: f32,
    /// 下边。
    pub bottom: f32,
}

impl Area {
    /// 点 (`x`, `y`) 到区域的横向、纵向距离，在区域内时为 0。
    fn distance(&self, x: f32, y: f32) -> (f32, f32) {
        let outside = |v: f32, from: f32, to: f32| (from - v).max(v - to).max(0.0);
        (
            outside(x, self.left, self.right),
            outside(y, self.top, self.bottom),
        )
    }

    /// 同时包含两块区域的最小区域。
    fn union(self, other: Area) -> Area {
        Area {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// 是否为中日韩文字或全角标点：与相邻的同类文字之间没有空格。
fn is_wide(c: char) -> bool {
    matches!(u32::from(c),
        0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF)
}

/// 字的相对宽度，用来在词的外框中估计各字的位置。
fn weight(c: char) -> f32 {
    match c {
        // 谚文音节与汉字同宽，但词之间有空格，不属于 `is_wide`。
        _ if is_wide(c) || ('\u{AC00}'..='\u{D7A3}').contains(&c) => 2.0,
        'm' | 'w' | 'M' | 'W' => 1.6,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' | '"' => 0.75,
        'i' | 'l' | 'j' | 'I' | '.' | ',' | ';' | ':' | '\'' | '|' | '!' => 0.55,
        _ if c.is_uppercase() => 1.35,
        _ => 1.0,
    }
}

/// 外框为 `area`（单位为点）的词 `text` 是否为竖排或旋转的文字：外框明显高大于宽，而按字的宽度估计
/// 应当宽大于高。
fn is_upright(area: &Area, text: &str) -> bool {
    let expected = text.chars().map(weight).sum::<f32>() / 2.0;
    expected > 1.2 && area.height() > (area.right - area.left) * 1.3
}

/// 读出的一个词，外框的单位为点。
struct RawWord {
    area: Area,
    text: String,
}

/// 读出的一行，外框的单位为点；没有词的行不保留。
struct RawLine {
    area: Area,
    words: Vec<RawWord>,
}

impl RawLine {
    fn first(&self) -> char {
        self.words[0].text.chars().next().unwrap_or(' ')
    }

    fn last(&self) -> char {
        let word = &self.words[self.words.len() - 1];
        word.text.chars().next_back().unwrap_or(' ')
    }

    /// 行首不能再断开的部分的宽度：中日韩文字为一个字，其他为连续的一段。
    fn first_unit(&self) -> f32 {
        let word = &self.words[0];
        let count = match is_wide(self.first()) {
            true => 1,
            false => word.text.chars().take_while(|&c| !is_wide(c)).count(),
        };
        let widths = |n| word.text.chars().take(n).map(weight).sum::<f32>();
        let share = widths(count) / widths(usize::MAX).max(f32::EPSILON);
        (word.area.right - word.area.left) * share
    }
}

/// 块 `next` 是否接着块 `block`：行距较大时 `pdftotext` 把一段的每一行单独作为一块。
///
/// 上下相邻、间距不超过一行、字号相近并且左右重叠的算作一块。
fn continues(block: &[RawLine], next: &[RawLine]) -> bool {
    let (Some(above), Some(below)) = (block.last(), next.first()) else {
        return false;
    };
    let (a, b) = (above.area, below.area);
    // 行中的符号可以使行框变高，字号按首个词判断。
    let sizes = [above, below].map(|line| line.words[0].area.height());
    let (small, large) = (sizes[0].min(sizes[1]), sizes[0].max(sizes[1]));
    let gap = b.top - a.bottom;
    large < small * 1.25
        && gap > -small * 0.5
        && gap < small
        && a.left < b.right
        && b.left < a.right
}

/// 块中第 `i` 行之后的换行是否保留。
///
/// 排版只在放不下时换行：这一行末尾的空白放得下下一行开头的字或词，说明换行是原有的，例如代码、
/// 列表和段落的末行。下一行比前后两行都缩进时是新的一段。
fn breaks_after(lines: &[RawLine], i: usize, right: f32) -> bool {
    let (line, next) = (&lines[i], &lines[i + 1]);
    let height = line.area.height();
    // 避头尾和单词间距使排满的行也可能差半个字。
    if right - line.area.right > next.first_unit() + height * 0.5 {
        return true;
    }
    // 段落的首行缩进并且排满；没有排满的是悬挂缩进的条目的末行。
    let indented = |other: &RawLine| next.area.left > other.area.left + height * 0.5;
    let full = |after: &RawLine| right - next.area.right < after.first_unit() + height * 0.5;
    let after = lines.get(i + 2);
    indented(line) && after.is_some_and(|after| indented(after) && full(after))
}

/// 两行相连时中间的文字，以及是否去掉前一行末尾的连字符。
fn joint(line: &RawLine, next: &RawLine) -> (&'static str, bool) {
    let (last, first) = (line.last(), next.first());
    let mut before = line.words[line.words.len() - 1].text.chars().rev().skip(1);
    if matches!(last, '-' | '\u{2010}' | '\u{AD}')
        && first.is_lowercase()
        && before.next().is_some_and(char::is_alphabetic)
    {
        return ("", true);
    }
    // 引号、省略号和破折号在中文中是全角的，但与西文共用码位。
    let shared = |c| matches!(c, '“' | '”' | '‘' | '’' | '…' | '—');
    let joined = (is_wide(last) || shared(last)) && (is_wide(first) || shared(first));
    match joined && (is_wide(last) || is_wide(first)) {
        true => ("", false),
        false => (" ", false),
    }
}

impl PageText {
    /// 解析 `pdftotext -bbox-layout` 的输出 `output`，`sizes` 是所输出的各页的大小。读不出
    /// 外框的词和行跳过，页数不符时返回 `None`。
    pub fn parse(output: &str, sizes: &[PageSize]) -> Option<Vec<PageText>> {
        let mut pages = Vec::new();
        let mut page = PageText::default();
        // 还没有加进页面的块，以及正在读的块。
        let (mut above, mut block) = (Vec::<RawLine>::new(), Vec::<RawLine>::new());
        // 正在读的一行的外框是否有效：读不出外框的行连同其中的词跳过。
        let mut in_line = false;
        // 每个标签各占一行。
        for line in output.lines().map(str::trim_start) {
            if line.starts_with("<page ") {
                page = PageText::default();
            } else if line.starts_with("<line ") {
                in_line = area(line).is_some();
                block.extend(area(line).map(|area| RawLine {
                    area,
                    words: Vec::new(),
                }));
            } else if let Some(rest) = line.strip_prefix("<word ") {
                if let Some(word) = raw_word(rest)
                    && let Some(line) = block.last_mut().filter(|_| in_line)
                {
                    line.words.push(word);
                }
            } else if line.starts_with("</block>") {
                block.retain(|line| !line.words.is_empty());
                if !continues(&above, &block) {
                    page.push_block(&above, *sizes.get(pages.len())?);
                    above.clear();
                }
                above.append(&mut block);
            } else if line.starts_with("</page>") {
                page.push_block(&above, *sizes.get(pages.len())?);
                above.clear();
                pages.push(std::mem::take(&mut page));
            }
        }
        (pages.len() == sizes.len()).then_some(pages)
    }

    /// 在末尾加上块 `lines`。
    fn push_block(&mut self, lines: &[RawLine], size: PageSize) {
        let (w, h) = (size.width.max(1.0) as f32, size.height.max(1.0) as f32);
        let scaled = |a: Area| Area {
            left: a.left / w,
            top: a.top / h,
            right: a.right / w,
            bottom: a.bottom / h,
        };
        let Some(whole) = lines.iter().map(|line| line.area).reduce(Area::union) else {
            return;
        };
        if !self.text.is_empty() {
            self.push("\n");
        }
        let first_line = self.lines.len();
        for (i, line) in lines.iter().enumerate() {
            let (mut end, mut hyphen) = ("", false);
            if let Some(next) = lines.get(i + 1) {
                (end, hyphen) = match breaks_after(lines, i, whole.right) {
                    true => ("\n", false),
                    false => joint(line, next),
                };
            }
            let first_word = self.words.len();
            for (j, word) in line.words.iter().enumerate() {
                if j > 0 {
                    self.push(" ");
                }
                let mut area = word.area;
                let mut text = word.text.as_str();
                // 去掉的连字符不属于任何字符，外框随之缩短。
                if hyphen && j + 1 == line.words.len() {
                    let cut = text.char_indices().next_back().map_or(0, |(at, _)| at);
                    let widths = |s: &str| s.chars().map(weight).sum::<f32>();
                    let share = widths(&text[..cut]) / widths(text);
                    area.right = area.left + (area.right - area.left) * share;
                    text = &text[..cut];
                }
                let (start, byte) = (self.len, self.text.len());
                self.push(text);
                self.words.push(Word {
                    area: scaled(area),
                    chars: start..self.len,
                    bytes: byte..self.text.len(),
                    upright: is_upright(&area, text),
                });
            }
            if hyphen {
                self.hyphens.push(self.lines.len());
            }
            self.lines
                .push((scaled(line.area), first_word..self.words.len()));
            self.push(end);
        }
        self.blocks
            .push((scaled(whole), first_line..self.lines.len()));
    }

    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.len += text.chars().count();
    }

    /// 整页的文字。
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 查找用的文字：块内的换行换成空格，跨行的匹配因此能够找到。各字符的偏移与 [`PageText::text`]
    /// 相同。
    pub fn search_text(&self) -> String {
        let ends: Vec<usize> = (self.blocks.iter())
            .map(|(_, lines)| self.line_chars(&self.lines[lines.end - 1]).end)
            .collect();
        let mut ends = ends.into_iter().peekable();
        let chars = self.text.chars().enumerate().map(|(i, c)| {
            // 块末的换行保留。
            while ends.next_if(|&end| end < i).is_some() {}
            if c == '\n' && ends.peek() != Some(&i) {
                ' '
            } else {
                c
            }
        });
        chars.collect()
    }

    /// 字符数。
    pub fn len(&self) -> usize {
        self.len
    }

    /// 是否没有文字，例如扫描的页面。
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 字符范围 `range` 中的文字，超出的部分忽略。
    pub fn slice(&self, range: Range<usize>) -> &str {
        let byte = |at: usize| {
            let mut starts = self.text.char_indices().map(|(byte, _)| byte);
            starts.nth(at).unwrap_or(self.text.len())
        };
        &self.text[byte(range.start)..byte(range.end.max(range.start))]
    }

    /// 字符范围 `range` 中的文字，按页面上的行换行，合并时去掉的连字符也保留。
    pub fn slice_lines(&self, range: Range<usize>) -> String {
        let mut text = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            let chars = self.line_chars(line);
            let next = (self.lines.get(i + 1)).map_or(self.len, |line| self.line_chars(line).start);
            let (start, end) = (range.start.max(chars.start), range.end.min(chars.end));
            if start < end {
                text.push_str(self.slice(start..end));
            }
            // 范围延伸到了下一行。
            if range.start < next && range.end > chars.end {
                if self.hyphens.binary_search(&i).is_ok() {
                    text.push('-');
                }
                text.push('\n');
            }
        }
        text
    }

    /// 离点 (`x`, `y`)（占页宽、页高的比例）最近的字符间位置；没有文字时为 0。
    ///
    /// 先取最近的块，再取其中的行：点在短行右侧时取这一行，不取更近的上一行或旁边的一栏。代码中
    /// 没有缩进的末行等短行可以单独成块：同一栏中有与点等高的块时，取该块而不取最近的块。
    pub fn offset_at(&self, x: f32, y: f32) -> usize {
        let square = |area: &Area| {
            let (dx, dy) = area.distance(x, y);
            dx * dx + dy * dy
        };
        let near = |a: f32, b: f32| a.total_cmp(&b);
        let blocks = self.blocks.iter().enumerate();
        let block = blocks.min_by(|a, b| near(square(&a.1.0), square(&b.1.0)));
        let Some((index, nearest)) = block else {
            return 0;
        };
        let level = (self.blocks.iter()).filter(|(area, _)| {
            let same_column = area.left < nearest.0.right && nearest.0.left < area.right;
            same_column && area.distance(x, y).1 == 0.0
        });
        let level = level.min_by(|a, b| near(square(&a.0), square(&b.0)));
        let level = level.or_else(|| self.short_line_before(index, x, y));
        let (_, lines) = level.unwrap_or(nearest);
        let line = self.lines[lines.clone()].iter().min_by(|a, b| {
            let key = |area: &Area| {
                let (dx, dy) = area.distance(x, y);
                (dy, dx, (y - (area.top + area.bottom) / 2.0).abs())
            };
            let (a, b) = (key(&a.0), key(&b.0));
            near(a.0, b.0).then(near(a.1, b.1)).then(near(a.2, b.2))
        });
        let word = line.and_then(|(_, words)| {
            let words = self.words[words.clone()].iter();
            words.min_by(|a, b| near(square(&a.area), square(&b.area)))
        });
        let Some(word) = word else {
            return 0;
        };
        if word.upright {
            let middle = (word.area.top + word.area.bottom) / 2.0;
            let chars = &word.chars;
            return if y < middle { chars.start } else { chars.end };
        }
        let edges = self.edges(word);
        let after = edges.windows(2).filter(|e| x > (e[0] + e[1]) / 2.0);
        word.chars.start + after.count()
    }

    /// 点 (`x`, `y`) 在一块末行的右侧，而最近的第 `nearest` 块是接在其后、位于点下方的一行（例如
    /// 居中的标题，编号与标题可以各自成块）时，返回末行所在的块。
    ///
    /// 两块之间还有更低的块时分属两栏，返回 `None`。
    fn short_line_before(&self, nearest: usize, x: f32, y: f32) -> Option<&(Area, Range<usize>)> {
        let below = self.blocks[nearest].0;
        let before = self.blocks[..nearest].iter().rposition(|b| b.0.top <= y)?;
        let last = self.lines[self.blocks[before].1.end - 1].0;
        let middle = (below.top + below.bottom) / 2.0;
        let mut between = self.blocks[before + 1..nearest].iter();
        let follows = below.top > y && between.all(|b| b.0.top < middle);
        let beside = x > last.right && last.distance(x, y).1 == 0.0;
        (follows && beside).then(|| &self.blocks[before])
    }

    /// 点 (`x`, `y`)（占页宽、页高的比例）处的字符的偏移，不在横排的词上时为 `None`。
    pub fn char_at(&self, x: f32, y: f32) -> Option<usize> {
        let on = |word: &&Word| !word.upright && word.area.distance(x, y) == (0.0, 0.0);
        let word = self.words.iter().find(on)?;
        let edges = self.edges(word);
        let passed = edges[1..].iter().filter(|&&right| right < x).count();
        Some((word.chars.start + passed).min(word.chars.end - 1))
    }

    /// 点 (`x`, `y`)（占页宽、页高的比例）是否在文字上。
    pub fn is_over_text(&self, x: f32, y: f32) -> bool {
        (self.lines.iter()).any(|(area, _)| area.distance(x, y) == (0.0, 0.0))
    }

    /// 一行的字符范围。
    fn line_chars(&self, (_, words): &(Area, Range<usize>)) -> Range<usize> {
        self.words[words.start].chars.start..self.words[words.end - 1].chars.end
    }

    /// 字符 `at` 所在的行的字符范围。
    pub fn line_at(&self, at: usize) -> Range<usize> {
        let i = (self.lines).partition_point(|line| self.line_chars(line).end < at);
        self.lines
            .get(i)
            .map_or(at..at, |line| self.line_chars(line))
    }

    /// 字符范围 `range` 覆盖的区域，每行一块。
    pub fn areas(&self, range: Range<usize>) -> Vec<Area> {
        let mut areas = Vec::new();
        let first = (self.lines).partition_point(|line| self.line_chars(line).end <= range.start);
        for line in &self.lines[first..] {
            if self.line_chars(line).start >= range.end {
                break;
            }
            let mut covered: Option<Area> = None;
            for word in &self.words[line.1.clone()] {
                let from = range.start.max(word.chars.start);
                let to = range.end.min(word.chars.end);
                if from >= to {
                    continue;
                }
                let mut part = word.area;
                if !word.upright {
                    let edges = self.edges(word);
                    part.left = edges[from - word.chars.start];
                    part.right = edges[to - word.chars.start];
                    (part.top, part.bottom) = (line.0.top, line.0.bottom);
                }
                covered = Some(covered.map_or(part, |c| c.union(part)));
            }
            areas.extend(covered);
        }
        areas
    }

    /// 词中各字的左边和最后一个字的右边。
    fn edges(&self, word: &Word) -> Vec<f32> {
        let mut edges = vec![0.0];
        let mut sum = 0.0;
        for c in self.text[word.bytes.clone()].chars() {
            sum += weight(c);
            edges.push(sum);
        }
        let scale = (word.area.right - word.area.left) / sum.max(f32::EPSILON);
        for edge in &mut edges {
            *edge = word.area.left + *edge * scale;
        }
        edges
    }
}

/// 读出一个词，`rest` 是 `<word ` 之后的部分；没有文字、读不出外框时为 `None`。
fn raw_word(rest: &str) -> Option<RawWord> {
    let text = rest.split_once('>')?.1.strip_suffix("</word>")?;
    let text: String = unescape(text).chars().filter(|c| !c.is_control()).collect();
    let area = area(rest)?;
    (!text.is_empty()).then_some(RawWord { area, text })
}

/// 读出标签 `tag` 中的外框，单位为点。
fn area(tag: &str) -> Option<Area> {
    let value = |name: &str| {
        let rest = tag.split_once(name)?.1.strip_prefix("=\"")?;
        let value = rest.split_once('"')?.0.parse::<f32>().ok()?;
        value.is_finite().then_some(value)
    };
    Some(Area {
        left: value("xMin")?,
        top: value("yMin")?,
        right: value("xMax")?,
        bottom: value("yMax")?,
    })
}

/// 还原 `pdftotext` 转义的字符。`&amp;` 最后还原，避免把原文中的 `&lt;` 再还原一次。
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests;
