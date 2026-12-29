//! 由源码生成的副本：有的模板把摘要等内容写进与 PDF 同名的文件（如 `paper.abs`）再读回来排版，
//! `SyncTeX` 记录的是副本中的行。副本中的文字与源码相同，这里按文字在两者之间换算。

use std::path::{Path, PathBuf};

use ropey::Rope;
use winc_backend::fs;
use winc_core::Lines;
use winc_preview::synctex::Synctex;

use super::lines_around;
use super::words::{Passage, REACH, Spot};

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

/// `file` 是副本时，返回它的第 `line` 行（从 1 起）中 `spot` 处的文字所在的 `.tex` 和行；`spot`
/// 不在那里时取这一行的第一个词。
pub(super) fn source_of(
    map: &Synctex,
    pdf: &Path,
    (file, line): (&Path, usize),
    spot: Option<&Spot>,
) -> Option<(PathBuf, usize)> {
    if !is_copy(file, pdf) {
        return None;
    }
    let text = read(file)?;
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
