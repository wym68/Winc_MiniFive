//! 由源码生成的副本：有的模板把摘要等内容写进与 PDF 同名的文件（如 `paper.abs`）再读回来排版，
//! `SyncTeX` 记录的是副本中的行。副本中的文字与源码相同，这里按文字在两者之间换算。

use std::path::{Path, PathBuf};

use ropey::Rope;
use winc_backend::fs;
use winc_core::Lines;
use winc_preview::synctex::Synctex;

use super::lines_around;
use super::words::{Passage, REACH, Spot};

/// 所点的位置与所在行的基线最多相距多少（bp）。
const ROW: f32 = 12.0;

/// `input` 是否是编译 `pdf` 时生成的文件：与它同名，又不是 `.tex`。
fn is_copy(input: &Path, pdf: &Path) -> bool {
    input.file_stem() == pdf.file_stem() && !is_tex(input)
}

fn is_tex(input: &Path) -> bool {
    (input.extension()).is_some_and(|e| e.eq_ignore_ascii_case("tex"))
}

fn read(file: &Path) -> Option<Rope> {
    let bytes = fs::read(file).ok()?;
    Some(Rope::from_str(
        &winc_editor::encoding::decode_unknown(&bytes).0,
    ))
}

/// `spot` 在 `file` 中的行（从 1 起）。前后相同的文字不足 [`REACH`] 个时不算：别处也会有这个词。
fn line_of(file: &Path, spot: &Spot) -> Option<usize> {
    let text = read(file)?;
    let whole = Passage::source(&text.substring(0, text.end_pos()));
    let (same, range) = whole.find(spot, |_| Some(0))?;
    (same >= REACH).then(|| text.line_of(range.start) + 1)
}

/// 排出源码中的 `spot` 的副本和其中的行（从 1 起）。
pub(super) fn copy_of(map: &Synctex, pdf: &Path, spot: &Spot) -> Option<(PathBuf, usize)> {
    (map.inputs().filter(|input| is_copy(input, pdf))).find_map(|input| {
        let line = line_of(input, spot)?;
        map.forward(input, line)?;
        Some((input.to_path_buf(), line))
    })
}

/// 副本中排在 PDF 第 `page` 页离页顶 `v`（bp）处的 `spot` 所在的文件和行（从 1 起），前后的文字须比
/// 记录指向的 `file` 第 `line` 行附近更吻合。
///
/// 读完副本后才断行，因此各行的第一个词记在读入副本的命令上，而不在副本中。
fn copy_at(
    map: &Synctex,
    pdf: &Path,
    (file, line): (&Path, usize),
    (page, v): (usize, f32),
    spot: &Spot,
) -> Option<(PathBuf, usize)> {
    let mut copies = (map.inputs())
        .filter(|input| is_copy(input, pdf) && map.forward(input, 1).is_some())
        .peekable();
    copies.peek()?;
    let here = read(file).and_then(|text| {
        let (passage, _) = lines_around(&text, line.saturating_sub(1).min(text.line_count() - 1));
        Some(passage.find(spot, |_| Some(0))?.0)
    });
    copies.find_map(|input| {
        let text = read(input)?;
        let on_row = |at: usize| {
            let rows = map.rows(input, text.line_of(at) + 1);
            (rows
                .iter()
                .any(|row| row.0 == page && (row.1 - v).abs() < ROW))
            .then_some(0)
        };
        let whole = Passage::source(&text.substring(0, text.end_pos()));
        let (same, range) = whole.find(spot, on_row)?;
        (Some(same) > here).then(|| (input.to_path_buf(), text.line_of(range.start) + 1))
    })
}

/// PDF 中 `place`（页，从 0 起；离页顶的距离）处的文字从副本排出时，返回它在 `.tex` 中的文件和行
/// （从 1 起）。`found` 是那里的记录指向的文件和行，`spot` 是那里的词；副本的这一行中没有这个词时取
/// 第一个词。
pub(super) fn source_of(
    map: &Synctex,
    pdf: &Path,
    found: (&Path, usize),
    place: (usize, f32),
    spot: Option<&Spot>,
) -> Option<(PathBuf, usize)> {
    let (file, line) = match is_copy(found.0, pdf) {
        true => (found.0.to_path_buf(), found.1),
        false => copy_at(map, pdf, found, place, spot?)?,
    };
    let text = read(&file)?;
    let line = line.saturating_sub(1).min(text.line_count() - 1);
    let (passage, start) = lines_around(&text, line);
    // PDF 中的公式也是文字，与源码的前后文不完全相同，因此换成副本中的前后文再查找。
    let clicked = spot
        .and_then(|spot| passage.find(spot, |at| Some(text.line_of(start + at).abs_diff(line))))
        .and_then(|(_, range)| passage.spot_at(range.start));
    let first = || {
        let from = text.line_start(line) - start;
        (from..text.line_end(line) - start).find_map(|at| passage.spot_at(at))
    };
    let spot = clicked.or_else(first)?;
    (map.inputs().filter(|input| is_tex(input)))
        .find_map(|input| Some((input.to_path_buf(), line_of(input, &spot)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 摘要各行的第一个词记在 `\maketitle` 上，仍对应到摘要；同一高度的其他文字留在记录的位置。
    #[test]
    fn the_first_word_of_a_row_belongs_to_the_copy() {
        let dir = std::env::temp_dir().join(format!("winc-copies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [tex, copy, pdf] = ["paper.tex", "paper.abs", "paper.pdf"].map(|name| dir.join(name));
        let words = "Small engines drive the pumps that move water through the valley\n";
        let keywords = "Keywords for engines, rivers and gardens\n\\maketitle\n";
        let source = [words, &"\n".repeat(9), keywords].concat();
        std::fs::write(&tex, source).unwrap();
        std::fs::write(&copy, words).unwrap();
        let records = "SyncTeX Version:1\nInput:1:paper.tex\nInput:2:paper.abs\nContent:\n{1\n\
                       k1,12:657818,26312704:0\nk2,1:6578180,26312704:0\n}1\n";
        let map = Synctex::parse(records, &dir);
        let line_of = |shown: &str, word: &str| {
            let spot = Passage::page(shown).spot_at(shown.find(word).unwrap());
            let v = map.forward(&copy, 1).unwrap().2;
            source_of(&map, &pdf, (&tex, 12), (0, v - 3.0), spot.as_ref()).map(|found| found.1)
        };
        let answers = (line_of(words, "engines"), line_of(keywords, "engines"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(answers, (Some(1), None));
    }
}
