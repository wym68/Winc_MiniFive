//! `text` 的测试：解析 `pdftotext -bbox-layout` 的输出，不运行 poppler-utils。

use super::*;

/// 一行的标签：左上角为 (`x`, `y`)，高 10 点；`words` 是各词的宽度和转义后的文字，词间隔 3 点。
fn line(x: f32, y: f32, words: &[(f32, &str)]) -> String {
    let tag = |name, x: f32, right: f32| {
        format!(
            r#"<{name} xMin="{x}" yMin="{y}" xMax="{right}" yMax="{}">"#,
            y + 10.0
        )
    };
    let mut at = x;
    let mut out = String::new();
    for (width, text) in words {
        out += &format!("{}{text}</word>\n", tag("word", at, at + width));
        at += width + 3.0;
    }
    format!("{}\n{out}</line>\n", tag("line", x, at - 3.0))
}

/// 段内的换行相连：中文之间不加空格，西文加一个空格，断词去掉连字符；没有排满的行和新的段落保留
/// 换行。位置与去掉连字符后的文字对应。
#[test]
fn wrapped_lines_are_joined_and_real_line_breaks_are_kept() {
    let blocks = [
        // 行距较大时一段的首行单独成块。
        line(0.0, 0.0, &[(100.0, "排版产生的换行不应")]),
        // 中文一行排满 100 点，末行没有排满；之后缩进的一行是新的一段。
        [
            line(0.0, 12.0, &[(40.0, "保留。")]),
            line(20.0, 24.0, &[(80.0, "新的一段&lt;甲&gt;")]),
            line(0.0, 36.0, &[(20.0, "乙")]),
        ]
        .concat(),
        [
            line(0.0, 60.0, &[(47.0, "A"), (50.0, "transfor-")]),
            line(0.0, 72.0, &[(47.0, "mation"), (50.0, "&amp;lt;")]),
            line(0.0, 84.0, &[(20.0, "end")]),
        ]
        .concat(),
    ];
    let blocks: String = blocks.map(|b| format!("<block>\n{b}</block>\n")).concat();
    let output = format!("<page width=\"100\" height=\"200\">\n{blocks}</page>\n");
    let size = PageSize {
        width: 100.0,
        height: 200.0,
    };
    let pages = PageText::parse(&output, &[size]).unwrap();
    let page = &pages[0];
    assert_eq!(
        page.text(),
        "排版产生的换行不应保留。\n新的一段<甲> 乙\nA transformation &lt; end"
    );

    // 断词的后一半选中第二行，选出的文字与所选的位置一致。
    let at = page.offset_at(0.0, 77.0 / 200.0);
    let end = page.offset_at(0.47, 77.0 / 200.0);
    assert_eq!(page.slice(at..end), "mation");
    let areas = page.areas(at - 1..end);
    assert_eq!(areas.len(), 2);
    assert!(areas[0].right < 1.0 && areas[1].left == 0.0);
    // 不合并时按页面上的行换行，保留连字符；只选到行末时不多出换行。
    assert_eq!(
        page.slice_lines(0..page.len()),
        "排版产生的换行不应\n保留。\n新的一段<甲>\n乙\nA transfor-\nmation &lt;\nend"
    );
    assert_eq!(page.slice_lines(at - 2..at), "or");
    assert_eq!(page.slice_lines(at - 2..at + 3), "or-\nmat");
    // 点在短行的右侧时取这一行，不取上一行。
    assert_eq!(page.offset_at(0.9, 17.0 / 200.0), 12);
    assert!(PageText::parse(&output, &[size, size]).is_none());
}

/// 点在很短的一行右侧时取这一行，即使上方另一块中较长的行离得更近；不因此取旁边一栏的行。
#[test]
fn a_point_beside_a_short_line_stays_on_that_line() {
    let blocks = [
        [
            line(0.0, 0.0, &[(40.0, "main{")]),
            line(20.0, 12.0, &[(40.0, "body;")]),
        ]
        .concat(),
        line(0.0, 24.0, &[(5.0, "}")]),
        line(70.0, 48.0, &[(30.0, "other")]),
    ];
    let blocks = blocks.map(|b| format!("<block>\n{b}</block>\n")).concat();
    let output = format!("<page width=\"100\" height=\"200\">\n{blocks}</page>\n");
    let size = PageSize {
        width: 100.0,
        height: 200.0,
    };
    let page = &PageText::parse(&output, &[size]).unwrap()[0];
    let end = page.text().find('}').unwrap() + 1;
    assert_eq!(page.offset_at(0.15, 29.0 / 200.0), end);
    assert_eq!(page.offset_at(0.15, 53.0 / 200.0), end);
}

/// 点在短行右侧很远处、离下方居中的标题更近时仍取这一行；分两栏时取点所在的一栏。
#[test]
fn a_point_far_beside_a_short_line_skips_the_heading_below() {
    let offset = |lines: &[String], x: f32, y: f32| {
        let blocks = lines.iter().map(|b| format!("<block>\n{b}</block>\n"));
        let blocks: String = blocks.collect();
        let output = format!("<page width=\"100\" height=\"200\">\n{blocks}</page>\n");
        let size = PageSize {
            width: 100.0,
            height: 200.0,
        };
        let page = PageText::parse(&output, &[size]).unwrap().remove(0);
        let at = page.offset_at(x / 100.0, y / 200.0);
        page.slice(0..at).to_owned()
    };
    let heading = [
        line(0.0, 0.0, &[(40.0, "body;")]),
        line(0.0, 24.0, &[(5.0, "}")]),
        line(50.0, 40.0, &[(5.0, "2")]),
        line(62.0, 39.0, &[(28.0, "Title")]),
    ];
    assert_eq!(offset(&heading, 60.0, 29.0), "body;\n}");
    let columns = [
        line(0.0, 100.0, &[(40.0, "a")]),
        line(0.0, 125.0, &[(40.0, "b")]),
        line(0.0, 150.0, &[(40.0, "c")]),
        line(60.0, 105.0, &[(40.0, "d")]),
        line(60.0, 142.0, &[(40.0, "e")]),
    ];
    assert_eq!(offset(&columns, 90.0, 130.0), "a\nb\nc\nd\ne");
}

/// 外框读不出的词和行只跳过自己，同一批中其余的文字照常读出；页数不符时整批失败。
#[test]
fn text_without_a_readable_box_is_skipped() {
    let page = |lines: &str| format!("<page>\n<block>\n{lines}</block>\n</page>\n");
    let good = line(0.0, 0.0, &[(40.0, "good"), (40.0, "word")]);
    let bad_word = good.replacen("<word xMin=\"0\"", "<word xMin=\"nan\"", 1);
    let bad_line = line(0.0, 20.0, &[(40.0, "lost")]).replacen("xMax", "xNone", 1);
    let output = [page(&format!("{bad_word}{bad_line}")), page(&good)].concat();
    let sizes = [PageSize {
        width: 100.0,
        height: 200.0,
    }; 2];
    let pages = PageText::parse(&output, &sizes).unwrap();
    let texts: Vec<&str> = pages.iter().map(PageText::text).collect();
    assert_eq!(texts, ["word", "good word"]);
    assert!(PageText::parse(&output, &sizes[..1]).is_none());
}
