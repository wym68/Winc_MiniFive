//! `win` 的测试：由 `pdftotext` 读出的文字和位置与 `Windows.Data.Pdf` 的页面对得上。

use std::path::PathBuf;

use winc_i18n::t;

use super::super::Document;
use super::text::choose;

/// 两页的 PDF：第一页 612 × 792 点；第二页带裁切框，并旋转 90 度。
fn sample() -> Vec<u8> {
    let page = |extra: &str, content: usize| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {extra} /Contents {content} 0 R \
             /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 \
             /BaseFont /Helvetica >> >> >> >>"
        )
    };
    let content = |text: &str| {
        let content = format!("BT /F1 36 Tf 72 600 Td ({text}) Tj ET");
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
    };
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_owned(),
        page("", 4),
        content("First page"),
        page("/CropBox [36 36 540 700] /Rotate 90", 6),
        content("Second"),
    ];
    let mut out = "%PDF-1.4\n".to_owned();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let xref = out.len();
    let count = objects.len() + 1;
    out += &format!("xref\n0 {count}\n0000000000 65535 f \n");
    for offset in offsets {
        out += &format!("{offset:010} 00000 n \n");
    }
    out += &format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
    out.into_bytes()
}

/// 需要 `PATH` 中有 poppler 的 `pdftotext`；CI 上设置 `WINC_TEST_POPPLER`，此时没有找到也算失败。
#[test]
fn text_lies_where_the_page_shows_it() {
    let doc = Document::from_bytes(&sample()).unwrap();
    let pages = match doc.text_source().unwrap().read(0..2) {
        Err(reason) if std::env::var_os("WINC_TEST_POPPLER").is_none() => {
            eprintln!("skipped: {reason}");
            return;
        }
        pages => pages.unwrap(),
    };
    assert_eq!(pages[0].text(), "First page");
    assert_eq!(pages[1].text(), "Second");

    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let first = pages[0].areas(0..5)[0];
    assert!(near(first.left, 72.0 / 612.0), "{first:?}");
    // 基线在页面顶边以下 192 点。
    assert!(first.top < 192.0 / 792.0 && first.bottom > 192.0 / 792.0);
    // 旋转后宽 664 点、高 504 点，文字自上而下，从顶边以下 36 点开始，基线在左边以右 564 点。
    let second = pages[1].areas(0..6)[0];
    assert!(near(second.top, 36.0 / 504.0), "{second:?}");
    assert!(second.left < 564.0 / 664.0 && second.right > 564.0 / 664.0);
}

/// 没有安装，和装的是其他同名程序时，提示不同。
#[test]
fn a_missing_program_and_a_wrong_one_are_told_apart() {
    let reason = |programs: &[PathBuf]| choose(programs).unwrap_err();
    assert_eq!(reason(&[]), t!("preview-pdf-text-needs-poppler-windows"));
    let other = std::env::current_exe().unwrap().with_file_name("other.exe");
    assert_eq!(reason(&[other]), t!("preview-pdf-text-wrong-program"));
}
