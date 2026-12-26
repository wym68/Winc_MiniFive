//! `pdf` 一节的读写规则。

use super::*;

/// `pdf` 一节。
pub(super) const PDF: &[Field] = &[
    Field {
        key: "zoom",
        hint: Hint::Number,
        read: |config, value, name, problems| {
            config.pdf_zoom = match value {
                Json::String(text) if text == "last" => Some(PdfZoom::Last),
                Json::Number(zoom) if PdfZoom::RANGE.contains(zoom) => {
                    Some(PdfZoom::Percent(zoom.round() as u16))
                }
                _ => {
                    problems.push(t!("config-pdf-zoom-invalid", name = name));
                    None
                }
            };
        },
        write: |config| {
            Some(match config.pdf_zoom? {
                PdfZoom::Last => Json::String("last".into()),
                PdfZoom::Percent(zoom) => number(f32::from(zoom)),
            })
        },
    },
    bool_field!("joinLines", pdf_join_lines),
    bool_field!("confirmLinks", pdf_confirm_links),
];
