//! 源码的一行在 PDF 上占的各行位置。

use std::path::Path;

use super::{Synctex, normalize};

impl Synctex {
    /// 文件 `file` 第 `line` 行（从 1 起）的内容所在的（页，从 0 起；离页顶的距离），按先后排列；
    /// 这一行没有自己的内容时为空。
    pub fn rows(&self, file: &Path, line: usize) -> Vec<(usize, f32)> {
        let file = normalize(file);
        let of_file = |tag: u32| (self.inputs.iter()).any(|(t, path)| *t == tag && *path == file);
        let mut rows: Vec<(usize, f32)> = (self.records.iter())
            .filter(|r| r.content && r.line as usize == line && (r.h, r.v) != (0.0, 0.0))
            .filter(|r| of_file(r.input))
            .map(|r| (r.page.saturating_sub(1) as usize, r.v))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        rows.dedup();
        rows
    }
}
