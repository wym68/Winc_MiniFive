//! PDF 预览的测试：翻页、缩放、查找、链接和位置的记录。

use std::collections::HashMap;

use winc_preview::pdf::{Area, Link, LinkTarget, OutlineItem, PageSize, PageText};
use winit::keyboard::NamedKey;

use super::*;
use crate::app::preview::pdf::{ContentsTarget, Place, page_rects};
use winc_config::LinkTrust;
use winc_keymap::Action;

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

/// 测试中每一页的大小。
const SIZE_OF_PAGE: PageSize = PageSize {
    width: 600.0,
    height: 800.0,
};

/// 打开一份有四页和两级目录的 PDF，左栏显示目录。页面大小和目录直接填入，不依赖渲染器。
fn contents_app(name: &str) -> App {
    let path = sample_folder(name).join("book.pdf");
    std::fs::write(&path, "%PDF-1.4\n").unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    app.advance_pdf();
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
    (app.preview.pdf).fill_for_test(vec![SIZE_OF_PAGE; 4], &outline);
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

#[test]
fn searching_the_outline_jumps_and_keeps_collapsed_entries() {
    let mut app = contents_app("pdf-contents-search");
    let press = |app: &mut App, key| {
        let key = winit::keyboard::Key::Named(key);
        match app.focus {
            Focus::PdfSearch => _ = app.pdf_search_key(&key),
            Focus::PdfContents => app.pdf_contents_key(&key),
            _ => panic!("焦点不在左栏"),
        }
        paint(app);
    };
    // 点击条目后，← 收起它，↓ 移到下一行，都不滚动正文。
    click_contents(&mut app, ContentsTarget::Row(1));
    press(&mut app, NamedKey::ArrowLeft);
    press(&mut app, NamedKey::ArrowDown);
    let collapsed = vec!["Intro", "Methods", "Results"];
    assert_eq!(listed(&app), (collapsed.clone(), Some("Results")));
    assert_eq!(app.preview.pdf.page, Some((1, 4)));

    // 搜索收起的条目的下级：一并列出上级，回车跳转。
    assert!(app.run_action(Action::Find));
    app.edit_field(|f| {
        f.set_text("dat");
        true
    });
    assert_eq!(listed(&app), (vec!["Methods", "Data"], Some("Data")));
    press(&mut app, NamedKey::Enter);
    assert_eq!(app.focus, Focus::PdfContents);
    assert_eq!(app.preview.pdf.page, Some((2, 4)));

    // 清空后上级仍是收起的；再按 Esc 焦点回到编辑区。
    assert!(app.run_action(Action::Find));
    press(&mut app, NamedKey::Escape);
    assert_eq!(listed(&app), (collapsed, Some("Methods")));
    press(&mut app, NamedKey::Escape);
    assert_eq!(app.focus, Focus::Editor);

    // 命令显示左栏、切换到目录并聚焦；隐藏左栏时焦点回到编辑区。
    app.update_state(|state| {
        state.pdf_strip_outline = false;
        state.pdf_thumbnails_hidden = true;
    });
    assert!(app.run_action(Action::FocusPdfOutline));
    assert_eq!(app.focus, Focus::PdfContents);
    assert!(app.pdf_contents_shown());
    app.toggle_pdf_thumbnails();
    app.settle_focus();
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn a_pdf_keeps_its_place_when_the_side_bar_opens_or_closes() {
    let mut app = contents_app("pdf-side-bar");
    // 侧栏收起、打开各一次，返回每次之后的阅读位置和滚动位置。
    let toggle_twice = |app: &mut App| {
        [(); 2].map(|()| {
            let width = app.preview.pdf.area.w;
            app.toggle_sidebar();
            paint(app);
            assert_ne!(app.preview.pdf.area.w, width);
            (app.pdf_reading().unwrap(), app.preview.pdf.scroll)
        })
    };
    app.preview.pdf.scroll_to_place(2, 0.25);
    paint(&mut app);
    // 上次绘制之后的滚动也计入。
    app.preview.pdf.scroll += 40.0;
    let page = app.preview.pdf.scroll;
    let places = toggle_twice(&mut app);
    assert!((places[1].1 - page).abs() < 1.0, "{places:?}");
    let ((first, a), (second, b)) = (places[0].0, places[1].0);
    assert_eq!((first, second), (2, 2));
    assert!(a > 0.25 && (a - b).abs() < 0.001, "{places:?}");

    // 位于文档开头时仍在开头。
    app.preview.pdf.scroll = 0.0;
    paint(&mut app);
    assert!(toggle_twice(&mut app).iter().all(|(_, y)| *y == 0.0));
}

#[test]
fn a_zoomed_pdf_keeps_its_horizontal_place_when_the_side_bar_opens_or_closes() {
    let mut app = contents_app("pdf-side-bar-zoomed");
    app.set_pdf_zoom(winc_config::PdfZoom::Percent(200));
    app.advance_pdf();
    paint(&mut app);
    // 内容比正文区域宽出的部分，即横向可以滚动的范围。
    let hidden = |app: &App| {
        let pdf = &app.preview.pdf;
        pdf.width - (pdf.area.w - pdf.strip.w)
    };
    // 依次位于左边缘、偏右处和右边缘。
    for part in [0.0, 0.7, 1.0] {
        app.preview.pdf.scroll_x = hidden(&app) * part;
        for _ in 0..2 {
            let before = hidden(&app);
            app.toggle_sidebar();
            paint(&mut app);
            let range = hidden(&app);
            assert!(range > 0.0 && (range - before).abs() > 1.0);
            let after = app.preview.pdf.scroll_x / range;
            assert!((after - part).abs() < 0.001, "{part}: {after}");
        }
    }
}

/// 每行一个词的一页文字，行宽 400、行高 20，左上角为 (100, 100)；页面大小同 [`contents_app`]。
fn text_page(lines: &[&str]) -> String {
    let tag = |name: &str, y: usize| {
        let bottom = y + 20;
        format!(r#"<{name} xMin="100" yMin="{y}" xMax="500" yMax="{bottom}">"#)
    };
    let lines = lines.iter().enumerate().map(|(i, text)| {
        let y = 100 + i * 100;
        let (line, word) = (tag("line", y), tag("word", y));
        format!("<block>\n{line}\n{word}{text}</word>\n</line>\n</block>\n")
    });
    let lines: String = lines.collect();
    format!("<page width=\"600\" height=\"800\">\n{lines}</page>\n")
}

/// 给 `app` 中的 PDF 填入各页的文字。
fn fill_text(app: &mut App, pages: &[&[&str]]) {
    let output: String = pages.iter().map(|lines| text_page(lines)).collect();
    let texts = PageText::parse(&output, &vec![SIZE_OF_PAGE; pages.len()]).unwrap();
    app.preview.pdf.fill_text_for_test(texts);
}

/// 第 `page` 页上 (`x`, `y`) 处（点）的窗口坐标。
fn on_page(app: &App, page: usize, x: f32, y: f32) -> (f32, f32) {
    let pdf = &app.preview.pdf;
    let sizes = pdf.pages.as_ref().unwrap().as_ref().unwrap();
    let left = pdf.area.x + pdf.strip.w;
    let (rects, ..) = page_rects(sizes, pdf.area.right() - left, pdf.zoom);
    let rect = rects[page];
    let at = (rect.x + x / 600.0 * rect.w, rect.y + y / 800.0 * rect.h);
    (left + at.0 - pdf.scroll_x, pdf.area.y + at.1 - pdf.scroll)
}

/// 拖选的文字跨行复制，右键菜单、全选作用于 PDF；文件重新打开后旧的选区不再生效。
#[test]
fn text_dragged_over_in_a_pdf_is_copied() {
    let mut app = contents_app("pdf-select");
    let pages: [&[&str]; 4] = [&["abcdefgh", "天地玄黄"], &["second"], &[], &["last"]];
    fill_text(&mut app, &pages);
    paint(&mut app);

    // 从第一行中间拖到第二行中间；各字等宽，分界在行宽的一半处。
    let (from, to) = (
        on_page(&app, 0, 300.0, 110.0),
        on_page(&app, 0, 300.0, 210.0),
    );
    app.on_mouse_move(from.0, from.1);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(to.0, to.1);
    // PRIMARY 选区在绘制之后写入：松开后鼠标不再移动时也要重绘。
    app.frame.dirty = false;
    app.on_mouse_up(MouseButton::Left);
    assert!(app.frame.dirty);
    assert!(app.run_action(Action::Copy));
    assert_eq!(app.clipboard_text().as_deref(), Some("efgh\n天地"));

    // 焦点在目录上时仍复制 PDF 中的选区。
    click_contents(&mut app, ContentsTarget::Row(0));
    app.set_clipboard(String::new(), false);
    assert!(app.run_action(Action::Copy));
    assert_eq!(app.clipboard_text().as_deref(), Some("efgh\n天地"));

    // 单击取消选区，全选包含每一页。
    let blank = on_page(&app, 0, 550.0, 160.0);
    click(&mut app, blank);
    assert_eq!(app.pdf_selected_text(), None);
    assert!(app.run_action(Action::SelectAll));
    let all = "abcdefgh\n天地玄黄\nsecond\nlast";
    assert_eq!(app.pdf_selected_text().as_deref(), Some(all));

    // 磁盘上的文件改变：重新打开，选区随旧的文字一起丢弃。
    let id = app.editor.active().unwrap().id;
    app.editor.document_mut(id).unwrap().revision += 1;
    app.advance_pdf();
    assert_eq!(app.preview.pdf.text.selection, None);
}

/// 位图与显示的大小不同时（过大的页面、缩放过渡中的旧位图、只有缩略图），选区的底色仍然透出文字。
#[test]
fn selected_text_shows_through_on_scaled_pages() {
    let mut app = contents_app("pdf-select-scaled");
    fill_text(&mut app, &[&["abcdefgh"], &[], &[], &[]]);
    // 黑白相间的竖条，每条一个像素宽，放大后每条宽几个像素。大小与左栏请求的缩略图相同，否则作为
    // 缩略图时会被移除。
    let (width, height) = (192, 256);
    let stripes = (0..width * height).flat_map(|i| {
        let v = if i % width % 2 == 0 { 0 } else { 255 };
        [v, v, v, 255]
    });
    let stripes = std::sync::Arc::new(winc_preview::image::Pixels {
        width,
        height,
        rgba: stripes.collect(),
    });
    let line = |app: &App| {
        let ((from, y), (to, _)) = (on_page(app, 0, 110.0, 110.0), on_page(app, 0, 490.0, 110.0));
        let image = app.frame.renderer.as_ref().unwrap().snapshot().unwrap();
        let px = |v: f32| (v * SCALE) as usize;
        let row = px(y) * image.width as usize;
        image.pixels[row + px(from)..row + px(to)].to_vec()
    };
    for kind in ["rendered", "previous", "thumb"] {
        let pdf = &mut app.preview.pdf;
        pdf.rendered.clear();
        pdf.previous.clear();
        pdf.thumbs.clear();
        match kind {
            "rendered" => _ = pdf.rendered.insert(0, stripes.clone()),
            "previous" => _ = pdf.previous.insert((0, false), stripes.clone()),
            _ => _ = pdf.thumbs.insert(0, stripes.clone()),
        }
        pdf.text.selection = None;
        app.state.pdf_strip_outline = kind != "thumb";
        paint(&mut app);
        let before = line(&app);
        app.preview.pdf.text.selection = Some(((0, 0), (0, 8)));
        paint(&mut app);
        let after = line(&app);
        let black = |line: &[u32]| line.iter().map(|p| p & 0xff_ffff == 0).collect::<Vec<_>>();
        assert!(black(&before).contains(&true), "{kind}");
        assert_eq!(black(&before), black(&after), "{kind}");
        let white = after.iter().filter(|&&p| p & 0xff_ffff == 0xff_ffff);
        assert_eq!(white.count(), 0, "{kind}");
    }
}

/// 查找从当前页开始，到末尾后从头继续；匹配可以跨行，跳到的匹配成为选区并滚动到可见。文件重新
/// 打开后迟到的结果不再生效。
#[test]
fn the_find_bar_searches_the_pages_of_a_pdf() {
    let mut app = contents_app("pdf-find");
    let pages: [&[&str]; 4] = [&["a needle"], &["none"], &["one needle", "two needle"], &[]];
    fill_text(&mut app, &pages);
    click_contents(&mut app, ContentsTarget::Row(1));
    assert_eq!(app.preview.pdf.page, Some((1, 4)));

    let blank = on_page(&app, 1, 550.0, 400.0);
    click(&mut app, blank);
    assert!(app.run_action(Action::Find));
    app.edit_field(|f| {
        f.set_text("needle");
        true
    });
    let mut seen = Vec::new();
    for _ in 0..4 {
        paint(&mut app);
        let (from, _) = app.preview.pdf.text.range().unwrap();
        seen.push((from.0, app.pdf_find_count().unwrap().1.unwrap()));
        assert_eq!(app.preview.pdf.page.unwrap().0, from.0);
        app.find_next(false);
    }
    assert_eq!(seen, [(2, 1), (2, 2), (0, 0), (2, 1)]);
    app.find_next(true);
    app.find_next(true);
    assert_eq!(app.preview.pdf.text.range().unwrap().0, (0, 2));
    assert_eq!(
        app.pdf_find_count(),
        Some((3, Some(0), false, false, false))
    );
    assert!(!app.can_replace());

    // 重新打开后原来的匹配不再列出，等新的文字读出；没有查完的查找在此期间不要求连续重绘。
    app.bars.search.query = "a needle".to_owned();
    app.update_pdf_search(std::time::Duration::ZERO);
    assert!(app.pdf_find_scanning());
    let id = app.editor.active().unwrap().id;
    app.editor.document_mut(id).unwrap().revision += 1;
    app.advance_pdf();
    assert!(!app.pdf_find_scanning());
    app.preview.pdf.fill_for_test(vec![SIZE_OF_PAGE; 4], &[]);
    fill_text(&mut app, &[&[], &["a needle"], &[], &[]]);
    app.advance_search();
    assert_eq!(app.pdf_find_count().unwrap().0, 1);
}

/// 单击链接跳到所指的页，后退回到原来的位置，前进回到离开时读到的位置；从链接上开始拖动选字时
/// 不跳转。
#[test]
fn clicking_a_pdf_link_jumps_and_going_back_returns() {
    let mut app = contents_app("pdf-links");
    fill_text(&mut app, &[&["abcdefgh"], &[], &[], &[]]);
    let link = Link {
        area: Area {
            left: 0.0,
            top: 0.0,
            right: 0.9,
            bottom: 0.3,
        },
        target: LinkTarget::Page(2, Some(0.5)),
    };
    (app.preview.pdf).fill_links_for_test(HashMap::from([(0, vec![link])]), [0; 32]);
    app.scroll_pdf(-30.0);
    paint(&mut app);
    app.track_navigation();
    let start = app.pdf_reading().unwrap();

    let (from, to) = (
        on_page(&app, 0, 100.0, 110.0),
        on_page(&app, 0, 400.0, 110.0),
    );
    app.on_mouse_move(from.0, from.1);
    assert_eq!(app.pointer.hover, Hover::PdfLink(0, 0));
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(to.0, to.1);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.pdf_reading(), Some(start));
    assert!(app.pdf_selected_text().is_some());

    let at = on_page(&app, 0, 500.0, 60.0);
    click(&mut app, at);
    paint(&mut app);
    let jumped = app.pdf_reading().unwrap();
    assert!(
        jumped.0 == 2 && (0.4..0.5).contains(&jumped.1),
        "{jumped:?}"
    );

    app.scroll_pdf(-50.0);
    paint(&mut app);
    let left = app.pdf_reading().unwrap();
    let near = |a: Place, b: Place| a.0 == b.0 && (a.1 - b.1).abs() < 1e-3;
    app.navigate_history(false);
    paint(&mut app);
    assert!(near(app.pdf_reading().unwrap(), start));
    app.navigate_history(true);
    paint(&mut app);
    assert!(near(app.pdf_reading().unwrap(), left));
}

/// 打开网址之前先确认；取消时不记录，勾选「不再询问」后只对这份文档生效，设置中重新开启确认后恢复
/// 询问。
#[test]
fn opening_a_pdf_url_asks_until_the_document_is_trusted() {
    let mut app = contents_app("pdf-urls");
    let link = Link {
        area: Area {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 0.3,
        },
        target: LinkTarget::Url("https://example.com/a".to_owned()),
    };
    (app.preview.pdf).fill_links_for_test(HashMap::from([(0, vec![link.clone()])]), [1; 32]);
    let path = app.editor.active().unwrap().path.clone().unwrap();
    // 单击链接，返回是否询问；询问时按 `never` 勾选「不再询问」，再按第 `button` 个按钮。
    let follow = |app: &mut App, never: bool, button: usize| {
        paint(app);
        let at = on_page(app, 0, 300.0, 100.0);
        click(app, at);
        paint(app);
        let Some(alert) = &app.overlays.alert else {
            return false;
        };
        assert_eq!(alert.detail, "https://example.com/a");
        let (check, button) = (alert.parts.checkbox.unwrap(), alert.parts.buttons[button]);
        if never {
            click(app, (check.x + 4.0, check.y + 4.0));
        }
        click(app, (button.x + 4.0, button.y + 4.0));
        assert!(app.overlays.alert.is_none());
        true
    };
    assert!(follow(&mut app, true, 1));
    assert!(follow(&mut app, false, 0));
    assert!(follow(&mut app, true, 0));
    assert!(!follow(&mut app, false, 0));
    let saved = winc_config::State::parse(&app.state.to_json());
    let trust = saved.place_of(&path).unwrap().opens_links;
    assert_eq!(trust, Some(LinkTrust::Content([1; 32])));

    // 同一路径换成内容不同的文件后重新询问，换回后不询问。
    let links = || HashMap::from([(0, vec![link.clone()])]);
    (app.preview.pdf).fill_links_for_test(links(), [2; 32]);
    assert!(follow(&mut app, false, 1));
    (app.preview.pdf).fill_links_for_test(links(), [1; 32]);
    assert!(!follow(&mut app, false, 0));
    assert_eq!(app.config.pdf_confirm_links, None);

    app.settings_toggle(Setting::PdfConfirmLinks);
    assert!(!follow(&mut app, false, 0));
    app.settings_toggle(Setting::PdfConfirmLinks);
    assert!(follow(&mut app, false, 1));

    // 设置在另一个窗口中关闭、重新开启时，同样恢复询问。
    assert!(follow(&mut app, true, 0));
    assert!(!follow(&mut app, false, 0));
    for confirm in [false, true] {
        let mut config = app.config.clone();
        config.pdf_confirm_links = Some(confirm);
        app.adopt_config(config);
    }
    assert!(follow(&mut app, false, 1));
}

/// 打开 PDF 时采用设置中的缩放并保持阅读位置，之后用户调整的倍数保留；选择「上次使用的缩放」时，
/// 重启后沿用最后一次的倍数。
#[test]
fn pdf_zoom_starts_from_the_setting() {
    let mut app = contents_app("pdf-zoom-default");
    assert!(app.preview.pdf.scroll_to_place(2, 0.5));
    paint(&mut app);
    let before = app.pdf_reading().unwrap();
    app.set_pdf_zoom(winc_config::PdfZoom::Percent(150));
    app.advance_pdf();
    paint(&mut app);
    assert_eq!(app.preview.pdf.zoom, 1.5);
    let after = app.pdf_reading().unwrap();
    assert_eq!(after.0, before.0);
    assert!((after.1 - before.1).abs() < 0.01);
    // 放大后比视口宽的页面居中；切换到别的标签再回来时重新打开，同样居中。
    let centered = |app: &App| {
        let pdf = &app.preview.pdf;
        let hidden = pdf.width - (pdf.area.w - pdf.strip.w);
        hidden > 0.0 && (pdf.scroll_x - hidden / 2.0).abs() < 1.0
    };
    assert!(centered(&app));
    app.new_file();
    app.advance_pdf();
    app.activate_tab(0);
    app.advance_pdf();
    (app.preview.pdf).fill_for_test(vec![SIZE_OF_PAGE; 4], &[]);
    paint(&mut app);
    assert!(centered(&app));
    assert!(app.zoom_pdf(Some(true), None));
    app.advance_pdf();
    assert_eq!(app.preview.pdf.zoom, 2.0);

    let mut next = contents_app("pdf-zoom-last");
    next.state = winc_config::State::parse(&app.state.to_json());
    next.config = winc_config::Config::parse(r#"{"pdf": {"zoom": "last"}}"#).0;
    next.advance_pdf();
    assert_eq!(next.preview.pdf.zoom, 2.0);
}
