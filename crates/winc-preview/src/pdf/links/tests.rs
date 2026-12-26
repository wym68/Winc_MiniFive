use super::*;

/// 页内的链接换算到显示出来的页面上：考虑页框的原点和旋转；网址、按名字查找的目标都能读出，运行
/// 程序的链接不列出。
#[test]
fn links_are_placed_on_the_displayed_page() {
    let file = "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R /Dests << /here [4 0 R /XYZ 0 150 null] >> >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [100 100 200 300] >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /Annots [5 0 R 6 0 R 7 0 R] >> endobj
4 0 obj << /Type /Page /Parent 2 0 R /Rotate 90 /Annots 8 0 R >> endobj
5 0 obj << /Subtype /Link /Rect [150 250 110 280] /A << /S /GoTo /D (here) >> >> endobj
6 0 obj << /Subtype /Link /Rect [0 0 9 9] /A << /S /Launch /F (run.sh) >> >> endobj
7 0 obj << /Subtype /Text /Rect [0 0 9 9] /Dest [3 0 R /Fit] >> endobj
8 0 obj [<< /Subtype /Link /Rect [110 100 120 150] /A << /S /URI /URI (https://a.b/c) >> >>] endobj
trailer << /Root 1 0 R >>
";
    let pages = links(file.as_bytes());
    let area = |link: &Link| {
        let Area {
            left,
            top,
            right,
            bottom,
        } = link.area;
        [left, top, right, bottom].map(|v| (v * 1000.0).round() as i32)
    };
    let [jump] = &pages[&0][..] else {
        panic!("{pages:?}");
    };
    assert_eq!(area(jump), [100, 100, 500, 250]);
    // 目标页横着放，不按高度对应。
    assert_eq!(jump.target, LinkTarget::Page(1, None));

    // 顺时针旋转 90 度：页面坐标的左下角显示在左上角。
    let [url] = &pages[&1][..] else {
        panic!("{pages:?}");
    };
    assert_eq!(area(url), [0, 100, 250, 200]);
    assert_eq!(url.target, LinkTarget::Url("https://a.b/c".to_owned()));
}
