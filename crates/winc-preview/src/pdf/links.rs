//! PDF 页面上的链接（`/Annots` 中的 `/Link`）：各条的位置，以及指向的页或网址。
//!
//! 与目录相同，直接读文件里的对象，各平台用同一份实现。指向其他文件、运行程序和执行脚本的链接
//! 不列出。

use std::collections::HashMap;

use super::objects::Obj;
use super::outline::{Page, Reader, page_box, read};
use super::text::Area;

/// 最多列出的链接数：防止伪造的文件占用过多内存。
const LINK_LIMIT: usize = 200_000;

/// 页面上的一条链接。
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// 在页面上的位置。
    pub area: Area,
    /// 指向的内容。
    pub target: LinkTarget,
}

/// 链接指向的内容。
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// 本文件的一页（从 0 起），以及页内位置，含义与 [`super::OutlineItem::top`] 相同。
    Page(usize, Option<f32>),
    /// 网址，按文件中所写，没有检查协议。
    Url(String),
}

/// 读出 PDF 文件内容 `bytes` 中各页（从 0 起）的链接，只含有链接的页；读不出来时为空。
pub fn links(bytes: &[u8]) -> HashMap<usize, Vec<Link>> {
    read(bytes, |reader| {
        let mut pages = HashMap::new();
        let mut room = LINK_LIMIT;
        for (&number, page) in &reader.pages {
            let annotations = (reader.file.object(number))
                .and_then(|object| reader.file.resolve(object.get(b"Annots")));
            let Some(Obj::Array(annotations)) = annotations else {
                continue;
            };
            let found: Vec<Link> = (annotations.iter())
                .filter_map(|annotation| link(reader, page, annotation))
                .take(room)
                .collect();
            room -= found.len();
            if !found.is_empty() {
                pages.insert(page.index, found);
            }
        }
        pages
    })
}

/// 第 `page` 页上的注释 `annotation`；不是链接，或目标不支持时为 `None`。
fn link(reader: &Reader<'_>, page: &Page, annotation: &Obj) -> Option<Link> {
    let annotation = reader.file.resolve(Some(annotation))?;
    if !matches!(annotation.get(b"Subtype"), Some(Obj::Name(kind)) if kind == b"Link") {
        return None;
    }
    let area = page.area(page_box(reader.file, annotation.get(b"Rect"))?)?;
    let target = match reader.target(&annotation) {
        Some((index, top)) => LinkTarget::Page(index, top),
        None => {
            let action = reader.file.resolve(annotation.get(b"A"))?;
            let Obj::Str(url) = reader.file.resolve(action.get(b"URI"))? else {
                return None;
            };
            LinkTarget::Url(super::outline::text(&url))
        }
    };
    Some(Link { area, target })
}

impl Page {
    /// 页面坐标里的矩形 `[左 下 右 上]` 在显示出来的页面上的位置；页框读不出来时为 `None`。
    fn area(&self, [left, bottom, right, top]: [f64; 4]) -> Option<Area> {
        let [x0, y0, x1, y1] = self.frame?;
        let (w, h) = (x1 - x0, y1 - y0);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        // 未旋转时到页面左沿、上沿的距离与页宽、页高之比。
        let (l, r) = ((left - x0) / w, (right - x0) / w);
        let (t, b) = ((y1 - top) / h, (y1 - bottom) / h);
        // 页面顺时针旋转后显示。
        let (left, top, right, bottom) = match self.rotate {
            90 => (1.0 - b, l, 1.0 - t, r),
            180 => (1.0 - r, 1.0 - b, 1.0 - l, 1.0 - t),
            270 => (t, 1.0 - r, b, 1.0 - l),
            _ => (l, t, r, b),
        };
        Some(Area {
            left: left as f32,
            top: top as f32,
            right: right as f32,
            bottom: bottom as f32,
        })
    }
}

#[cfg(test)]
mod tests;
