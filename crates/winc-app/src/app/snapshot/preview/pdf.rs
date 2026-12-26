//! PDF 预览的测试：翻页、缩放、查找和位置的记录。

use winc_preview::pdf::{OutlineItem, PageSize};

use super::*;
use crate::app::preview::pdf::ContentsTarget;

/// 预览中的 PDF 可以被其他程序改写，例如 LaTeX、Typst 重新编译：预览不占用文件，改写后按新的
/// 内容重新打开。回归：Windows 上按路径打开时系统映射着整个文件，改写失败（#609）。
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_previewed_pdf_can_be_rewritten_by_other_programs() {
    let dir = sample_folder("pdf-rewrite");
    let path = dir.join("论文.pdf");
    std::fs::write(&path, sample_pdf(3)).unwrap();
    let mut app = open_pdf(&path, false);
    let count = |app: &App| {
        let pages = app.preview.pdf.pages.as_ref().unwrap();
        pages.as_ref().unwrap().len()
    };
    assert_eq!(count(&app), 3);

    // 渲染线程仍持有文档时改写文件。
    std::fs::write(&path, sample_pdf(5)).unwrap();
    app.check_disk();
    for _ in 0..3 {
        paint(&mut app);
        app.wait_for_pdf();
    }
    assert_eq!(count(&app), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 打开一份有四页和两级目录的 PDF，左栏显示目录。页面大小和目录直接填入，不依赖渲染器。
fn contents_app(name: &str) -> App {
    let path = sample_folder(name).join("book.pdf");
    std::fs::write(&path, "%PDF-1.4\n").unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    let page = PageSize {
        width: 600.0,
        height: 800.0,
    };
    let item = |title: &str, level, page| OutlineItem {
        title: title.to_owned(),
        level,
        page: Some(page),
        top: None,
    };
    let outline = [
        item("Intro", 0, 0),
        item("Methods", 0, 1),
        item("Data", 1, 2),
        item("Results", 0, 3),
    ];
    (app.preview.pdf).fill_for_test(vec![page; 4], &outline);
    paint(&mut app);
    click_contents(&mut app, ContentsTarget::Outline);
    app
}

/// 点击左栏中的 `target`，等滚动结束。
fn click_contents(app: &mut App, target: ContentsTarget) {
    let hits = &app.hits.pdf_contents;
    let (rect, _) = *hits.iter().find(|(_, t)| *t == target).unwrap();
    click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(app);
}

/// 左栏列出的条目的标题，以及突出显示的一条。
fn listed(app: &App) -> (Vec<&str>, Option<&str>) {
    let contents = &app.preview.pdf.contents;
    let rows = contents.rows();
    let title = |i: usize| contents.items[i].name.as_str();
    let highlight = app.pdf_contents_highlight(&rows).map(title);
    (rows.into_iter().map(title).collect(), highlight)
}

#[test]
fn the_strip_lists_the_outline_and_jumps_to_its_pages() {
    let mut app = contents_app("pdf-contents");
    assert_eq!(listed(&app).0, ["Intro", "Methods", "Data", "Results"]);

    click_contents(&mut app, ContentsTarget::Row(2));
    assert_eq!(app.preview.pdf.page, Some((2, 4)));
    assert_eq!(listed(&app).1, Some("Data"));

    // 收起上级后不再列出下级，突出显示的是上级。
    click_contents(&mut app, ContentsTarget::Arrow(1));
    assert_eq!(
        listed(&app),
        (vec!["Intro", "Methods", "Results"], Some("Methods"))
    );

    // 拖动右边缘调整宽度，正文仍在原来的页；松开后记入状态。
    let edge = app.pdf_strip_edge().unwrap();
    app.on_mouse_move(edge.x + 2.0, edge.y + 200.0);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(edge.x + 2.0 - 40.0, edge.y + 200.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(app.state.pdf_strip_width, Some(200.0));
    assert_eq!(app.preview.pdf.strip.w, 200.0);
    assert_eq!(app.preview.pdf.page, Some((2, 4)));

    // 换回缩略图，左栏变窄，正文仍在原来的页。
    click_contents(&mut app, ContentsTarget::Thumbnails);
    assert_eq!(app.preview.pdf.page, Some((2, 4)));
    assert!(!app.hits.pdf_thumbs.is_empty());
}
