//! PDF 预览的显示方式在状态文件中的读写。

use std::collections::BTreeMap;

use super::{State, widths};
use crate::json::Json;

impl State {
    /// 从状态文件的根对象 `root` 读出 PDF 预览的各项。
    pub(super) fn read_pdf(&mut self, root: &BTreeMap<String, Json>) {
        let on = |key: &str| root.get(key).and_then(Json::as_bool) == Some(true);
        self.pdf_thumbnails_hidden = on("pdfThumbnailsHidden");
        self.pdf_strip_outline = on("pdfStripOutline");
        self.pdf_strip_width = widths::read(root, "pdfStripWidth");
        self.pdf_zoom = widths::read(root, "pdfZoom");
        self.pdf_original_colors = on("pdfOriginalColors");
    }

    /// 把 PDF 预览中与默认值不同的各项加入 `fields`。
    pub(super) fn pdf_fields(&self, fields: &mut Vec<(&'static str, Json)>) {
        if self.pdf_thumbnails_hidden {
            fields.push(("pdfThumbnailsHidden", Json::Bool(true)));
        }
        if self.pdf_strip_outline {
            fields.push(("pdfStripOutline", Json::Bool(true)));
        }
        fields.extend(widths::json("pdfStripWidth", self.pdf_strip_width));
        fields.extend(widths::json("pdfZoom", self.pdf_zoom));
        if self.pdf_original_colors {
            fields.push(("pdfOriginalColors", Json::Bool(true)));
        }
    }
}
