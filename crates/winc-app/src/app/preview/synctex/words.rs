//! 在源码和 PDF 的文字之间找对应的词：两侧都化成只含字母、数字和汉字的序列，同一个词出现多次时，
//! 取前后文字相同最多的一处。

use std::ops::Range;

/// 比较时词的两侧各看多少个字符。
pub(super) const REACH: usize = 24;
/// 汉字没有词的界限，找到所点的字后两侧最多各带上多少个相连的汉字。
const HAN_REACH: usize = 3;

/// 所点的词和它前后的文字。
#[derive(Debug, Clone)]
pub(in crate::app) struct Spot {
    /// 前面的字符，离词最近的在前。
    before: Vec<char>,
    word: Vec<char>,
    after: Vec<char>,
}

/// 一段文字，和其中参与比对的字符。
pub(super) struct Passage {
    text: Vec<char>,
    /// 参与比对的字符，和它在 `text` 中的下标。
    letters: Vec<(char, usize)>,
}

fn is_han(c: char) -> bool {
    c.is_alphanumeric()
        && matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// 是否是按空格分词的文字中的字符。
fn is_letter(c: char) -> bool {
    c.is_alphanumeric() && !is_han(c)
}

/// `chars` 中从 `from` 起的一组 `open…close` 之后的下标，不是以 `open` 开头时返回 `from`；没有
/// 写完时到末尾。
fn after_group(chars: &[char], from: usize, open: char, close: char) -> usize {
    if chars.get(from) != Some(&open) {
        return from;
    }
    let mut depth = 0;
    let mut at = from;
    while let Some(&c) = chars.get(at) {
        at += 1;
        match c {
            '\\' => at += 1,
            _ if c == open => depth += 1,
            _ if c == close => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    at.min(chars.len())
}

/// 命令 `name` 的第一个参数是否不出现在排出的文字中。
fn hides_argument(name: &str) -> bool {
    matches!(
        name,
        "begin"
            | "end"
            | "label"
            | "ref"
            | "eqref"
            | "pageref"
            | "autoref"
            | "cref"
            | "Cref"
            | "nameref"
            | "href"
            | "input"
            | "include"
            | "includegraphics"
            | "bibliography"
            | "bibliographystyle"
            | "usepackage"
            | "documentclass"
            | "vspace"
            | "hspace"
    ) || name.to_ascii_lowercase().contains("cite")
}

/// 从 `chars` 的 `from` 起找相连的 `end`，返回其后的下标；跳过转义的字符。
fn after_mark(chars: &[char], from: usize, end: &[char]) -> Option<usize> {
    let mut at = from;
    while at < chars.len() {
        if chars[at..].starts_with(end) {
            return Some(at + end.len());
        }
        at += if chars[at] == '\\' { 2 } else { 1 };
    }
    None
}

/// 源码一行中排出来的字符的下标：去掉注释、命令、公式，和标签、引用等命令的参数。
///
/// 没有在这一行结束的公式不去掉：逐行处理，一处写法不影响其他行。
fn printed(line: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&c) = line.get(at) {
        let next = line.get(at + 1).copied();
        at = match (c, next) {
            ('%', _) => break,
            ('$', Some('$')) => after_mark(line, at + 2, &['$', '$']).unwrap_or(at + 2),
            ('$', _) => after_mark(line, at + 1, &['$']).unwrap_or(at + 1),
            ('\\', Some('(')) => after_mark(line, at + 2, &['\\', ')']).unwrap_or(at + 2),
            ('\\', Some('[')) => after_mark(line, at + 2, &['\\', ']']).unwrap_or(at + 2),
            ('\\', Some(n)) if n.is_ascii_alphabetic() => {
                let name = line[at + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphabetic());
                let name: String = name.collect();
                let mut end = at + 1 + name.len();
                if line.get(end) == Some(&'*') {
                    end += 1;
                }
                if hides_argument(&name) {
                    while line.get(end) == Some(&'[') {
                        end = after_group(line, end, '[', ']');
                    }
                    end = after_group(line, end, '{', '}');
                }
                end
            }
            ('\\', _) => at + 2,
            _ => {
                out.push(at);
                at + 1
            }
        };
    }
    out
}

impl Passage {
    /// PDF 一页的文字。
    pub(super) fn page(text: &str) -> Passage {
        let text: Vec<char> = text.chars().collect();
        let shown = 0..text.len();
        Self::new(text, shown)
    }

    /// 源码中相连的几行。
    pub(super) fn source(text: &str) -> Passage {
        let text: Vec<char> = text.chars().collect();
        let mut shown = Vec::new();
        let mut start = 0;
        for line in text.split_inclusive(|&c| c == '\n' || c == '\r') {
            shown.extend(printed(line).into_iter().map(|at| start + at));
            start += line.len();
        }
        Self::new(text, shown)
    }

    /// `shown` 是 `text` 中排出来的字符的下标。
    fn new(text: Vec<char>, shown: impl IntoIterator<Item = usize>) -> Passage {
        let mut letters = Vec::new();
        for at in shown {
            match text[at] {
                'ﬀ' => letters.extend(['f', 'f'].map(|c| (c, at))),
                'ﬁ' => letters.extend(['f', 'i'].map(|c| (c, at))),
                'ﬂ' => letters.extend(['f', 'l'].map(|c| (c, at))),
                'ﬃ' => letters.extend(['f', 'f', 'i'].map(|c| (c, at))),
                'ﬄ' => letters.extend(['f', 'f', 'l'].map(|c| (c, at))),
                c if c.is_alphanumeric() => letters.push((c, at)),
                _ => {}
            }
        }
        Passage { text, letters }
    }

    /// 下标 `pos` 处的词（汉字为一个字）和前后的文字；这里没有词，或词没有排出来时为 `None`。
    pub(super) fn spot_at(&self, pos: usize) -> Option<Spot> {
        let is = |at: usize, kind: fn(char) -> bool| self.text.get(at).is_some_and(|&c| kind(c));
        // 点在词的最后一个字符右半时，位置在词后。
        let mut near = [Some(pos), pos.checked_sub(1)].into_iter().flatten();
        let at = near.find(|&at| is(at, char::is_alphanumeric))?;
        let (mut from, mut to) = (at, at + 1);
        if !is(at, is_han) {
            while from > 0 && is(from - 1, is_letter) {
                from -= 1;
            }
            while is(to, is_letter) {
                to += 1;
            }
        }
        let first = self.letters.partition_point(|&(_, at)| at < from);
        let last = self.letters.partition_point(|&(_, at)| at < to);
        let only = |letters: &[(char, usize)]| letters.iter().map(|&(c, _)| c).collect();
        (first < last).then(|| Spot {
            before: (self.letters[..first].iter().rev().take(REACH))
                .map(|&(c, _)| c)
                .collect(),
            word: only(&self.letters[first..last]),
            after: only(&self.letters[last..self.letters.len().min(last + REACH)]),
        })
    }

    /// 与 `spot` 对应的一处：（前后相同的字符数，要选中的范围）。
    ///
    /// `distance` 返回某个下标离预期位置的远近，不在查找范围内时为 `None`；前后相同的字符一样多时
    /// 取最近的一处，仍相同时取第一处。
    pub(super) fn find(
        &self,
        spot: &Spot,
        distance: impl Fn(usize) -> Option<usize>,
    ) -> Option<(usize, Range<usize>)> {
        let size = spot.word.len();
        let mut best: Option<(usize, usize, usize)> = None;
        for start in 0..(self.letters.len() + 1).saturating_sub(size) {
            let word = self.letters[start..start + size].iter().map(|l| &l.0);
            if !word.eq(&spot.word) {
                continue;
            }
            let Some(far) = distance(self.letters[start].1) else {
                continue;
            };
            let before = self.letters[..start].iter().rev().zip(&spot.before);
            let after = self.letters[start + size..].iter().zip(&spot.after);
            let same = before.take_while(|(a, b)| a.0 == **b).count()
                + after.take_while(|(a, b)| a.0 == **b).count();
            if best.is_none_or(|(s, f, _)| same > s || same == s && far < f) {
                best = Some((same, far, start));
            }
        }
        let (same, _, start) = best?;
        let (from, to) = (self.letters[start].1, self.letters[start + size - 1].1 + 1);
        Some((same, self.widen(from..to)))
    }

    /// `range` 是汉字时带上两侧相连的汉字。
    fn widen(&self, range: Range<usize>) -> Range<usize> {
        if !is_han(self.text[range.start]) {
            return range;
        }
        let han = |c: &&char| is_han(**c);
        let before = self.text[..range.start].iter().rev();
        let after = self.text[range.end..].iter();
        range.start - before.take(HAN_REACH).take_while(han).count()
            ..range.end + after.take(HAN_REACH).take_while(han).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同一个词出现多次，夹有命令、公式、引用和连字时，两个方向都对应到同一处；公式和命令中没有词。
    #[test]
    fn repeated_words_are_told_apart_by_the_text_around_them() {
        let source = "The \\emph{model} fits $x$ data~\\cite{model}. % model\nOne more model \
                      ran, 结果表明模型有效。\n";
        let page = "The model ﬁts x data [3]. One more\nmodel ran, 结果表明模型有效。";
        let (tex, pdf) = (Passage::source(source), Passage::page(page));
        let index = |text: &str, word: &str, nth: usize| {
            let byte = text.match_indices(word).nth(nth).unwrap().0;
            text[..byte].chars().count()
        };
        // （词，源码中第几次出现，页面中第几次出现，页面中选中的文字）
        for (word, a, b, marked) in [
            ("model", 0, 0, "model"),
            ("model", 3, 1, "model"),
            ("data", 0, 0, "data"),
            ("模", 0, 0, "果表明模型有效"),
        ] {
            let (a, b) = (index(source, word, a), index(page, word, b));
            let everywhere = |_| Some(0);
            let (_, found) = pdf.find(&tex.spot_at(a).unwrap(), everywhere).unwrap();
            assert!(found.contains(&b), "{word}");
            assert_eq!(pdf.text[found].iter().collect::<String>(), marked);
            let (_, found) = tex.find(&pdf.spot_at(b).unwrap(), everywhere).unwrap();
            assert!(found.contains(&a), "{word}");
        }
        for (hidden, nth) in [("emph", 0), ("x$", 0), ("model", 1), ("model", 2)] {
            assert!(
                tex.spot_at(index(source, hidden, nth)).is_none(),
                "{hidden}"
            );
        }
        assert!(pdf.find(&tex.spot_at(0).unwrap(), |_| None).is_none());
    }
}
