//! 源码与外部编译的 PDF 之间跳转的测试。PDF 的内容是假的：匹配和查询不依赖 PDF 渲染。

use winc_preview::pdf::{PageSize, PageText};

use super::*;

/// 源文件 `source` 的对照：第 `line` 行在第 1 页纵 40 bp 处，第 15 行在第 2 页纵 400 bp 处。
fn sample(source: &Path, line: usize) -> String {
    format!(
        "SyncTeX Version:1\nInput:1:{}\nMagnification:1000\nUnit:1\nX Offset:0\nY Offset:0\n\
         Content:\n{{1\nk1,{line}:657818,2631270:0\n}}1\n{{2\nk1,15:657818,26312704:0\n}}2\n",
        source.display()
    )
}

/// 建好 `src/main.tex` 和 `out/`，返回两者的路径。
fn project(name: &str) -> (PathBuf, PathBuf) {
    let dir = sample_folder(name);
    let (tex, out) = (dir.join("src/main.tex"), dir.join("out"));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(&tex, "text\n".repeat(20)).unwrap();
    (tex, out)
}

fn active_path(app: &App) -> PathBuf {
    app.editor.active().unwrap().path.clone().unwrap()
}

fn caret_line(app: &App) -> usize {
    let doc = app.editor.active().unwrap();
    doc.text().pos_to_line_col(doc.selection.head).0
}

/// 按住 `⇧` 双击 `at`，等后台的查询完成。
fn shift_double_click(app: &mut App, at: (f32, f32)) {
    app.pointer.last_click = None;
    app.pointer.modifiers = winit::keyboard::ModifiersState::SHIFT;
    double_click(app, at);
    app.pointer.modifiers = Default::default();
    app.wait_for_synctex();
}

/// 在当前源文件的第 `line` 行（从 1 起，已在视口中）上按住 `⇧` 双击。
fn double_click_line(app: &mut App, line: usize) {
    let (text, height) = (app.layout.text, app.fonts.line_height);
    let y = text.y + (line as f32 - 0.5) * height;
    shift_double_click(app, (text.x + 3.0, y));
}

#[test]
fn double_clicks_lead_from_source_to_external_pdf_and_back() {
    let (tex, out) = project("synctex-jump");
    let (pdf, synctex) = (out.join("paper.pdf"), out.join("paper.synctex"));
    // 每行都有 `text`，第 15 行的前面多一个词。
    let lines = [
        "text\n".repeat(14),
        "one text\n".to_owned(),
        "text\n".repeat(5),
    ];
    std::fs::write(&tex, lines.concat()).unwrap();
    std::fs::write(&pdf, "%PDF-1.4\n").unwrap();
    std::fs::write(&synctex, sample(&tex, 12)).unwrap();
    let mut app = app_with(&tex, false);
    app.open_path(&pdf);
    paint(&mut app);

    // 源码到 PDF：第 15 行在第 2 页的一半处，滚动到视口上方三分之一处。
    assert!(app.show_tab(&tex));
    paint(&mut app);
    double_click_line(&mut app, 15);
    assert_eq!(active_path(&app), pdf);
    // 双击的第一下扩展的选区已收回到双击处。
    let mut docs = app.editor.documents.iter();
    let source = docs.find(|d| d.path.as_ref() == Some(&tex)).unwrap();
    assert_eq!(source.selection.anchor, source.selection.head);
    assert_eq!(source.text().pos_to_line_col(source.selection.head).0, 14);
    app.advance_pdf();
    let page = PageSize {
        width: 600.0,
        height: 800.0,
    };
    let area = app.layout.editor;
    let view = &mut app.preview.pdf;
    view.area = area;
    view.pages = Some(Ok(Arc::from([page, page])));
    let (rects, _) = view.lay_out(&[page, page], area.w);
    let expected = rects[1].y + rects[1].h / 2.0 - area.h / 3.0;
    assert!((view.scroll - expected).abs() < 1.0);

    // PDF 到源码：双击刚才跳到的位置，选中对应的词。
    let word = |text: &str, left: u32| {
        let area = format!(
            "xMin=\"{left}\" yMin=\"390\" xMax=\"{}\" yMax=\"405\"",
            left + 40
        );
        format!("<word {area}>{text}</word>\n")
    };
    let line = "<line xMin=\"230\" yMin=\"390\" xMax=\"320\" yMax=\"405\">\n";
    let words = word("one", 230) + &word("text", 280);
    let output = format!("<page >\n</page>\n<page >\n{line}{words}</line>\n</block>\n</page>\n");
    view.fill_text_for_test(PageText::parse(&output, &[page, page]).unwrap());
    let at = (area.x + area.w / 2.0, area.y + area.h / 3.0);
    shift_double_click(&mut app, at);
    assert_eq!((active_path(&app), caret_line(&app)), (tex.clone(), 14));
    let source = app.editor.active().unwrap();
    let start = source.text().line_start(14);
    assert_eq!(
        source.selection,
        winc_core::Selection::new(start + 4, start + 8)
    );

    // 重新编译后使用新的对照；没有页面文字时到行首。
    std::fs::write(&synctex, sample(&tex, 5)).unwrap();
    app.source_from_pdf(pdf, (0, 10.0, 41.0), None);
    app.wait_for_synctex();
    assert_eq!((active_path(&app), caret_line(&app)), (tex, 4));
    let source = app.editor.active().unwrap();
    assert_eq!(source.selection.head, source.text().line_start(4));
}

/// 模板把摘要写进 `paper.abs` 再读回来排版，位置都记在这个副本上：两个方向仍对应到 `.tex`。
#[test]
fn an_abstract_typeset_from_a_copy_leads_to_the_source() {
    let (tex, out) = project("synctex-copy");
    let (pdf, copy) = (out.join("paper.pdf"), out.join("paper.abs"));
    let words = "Small engines drive the pumps that move water through the valley\n";
    let lines = ["text\n".repeat(10), words.to_owned(), "text\n".repeat(9)];
    std::fs::write(&tex, lines.concat()).unwrap();
    std::fs::write(&copy, words).unwrap();
    std::fs::write(&pdf, "%PDF-1.4\n").unwrap();
    let records = format!(
        "SyncTeX Version:1\nInput:1:{}\nInput:2:{}\nMagnification:1000\nUnit:1\nX Offset:0\n\
         Y Offset:0\nContent:\n{{1\nk1,2:657818,2631270:0\nk2,1:657818,26312704:0\n}}1\n",
        tex.display(),
        copy.display()
    );
    std::fs::write(out.join("paper.synctex"), records).unwrap();
    let mut app = app_with(&tex, false);
    app.open_path(&pdf);
    assert!(app.show_tab(&tex));
    paint(&mut app);

    double_click_line(&mut app, 11);
    let (path, page, v) = app.preview.pdf.goto.clone().unwrap();
    assert_eq!((path, page, v.round()), (pdf.clone(), 0, 400.0));

    app.source_from_pdf(pdf, (0, 10.0, 400.0), None);
    app.wait_for_synctex();
    assert_eq!((active_path(&app), caret_line(&app)), (tex, 10));
}

#[test]
fn the_pdf_built_from_the_source_is_chosen() {
    let (tex, out) = project("synctex-choose");
    let (ours, other) = (out.join("ours.pdf"), out.join("other.pdf"));
    for (pdf, source) in [(&ours, tex.clone()), (&other, out.join("main.tex"))] {
        std::fs::write(pdf, "%PDF-1.4\n").unwrap();
        std::fs::write(pdf.with_extension("synctex"), sample(&source, 12)).unwrap();
    }
    let mut app = app_with(&tex, false);
    // `other` 最近看过，但不包含当前源文件；`ours` 是恢复会话后尚未读取的标签。
    app.open_path(&other);
    paint(&mut app);
    app.editor.open_document_pending(&ours);
    assert!(app.show_tab(&tex));
    paint(&mut app);
    double_click_line(&mut app, 12);
    assert_eq!(active_path(&app), ours);
}

/// 分栏预览 `main.tex` 编译出的 6 页 PDF 的窗口，以及源文件的路径。
fn latex_split(name: &str) -> (App, PathBuf) {
    let (tex, out) = project(name);
    std::fs::write(&tex, "text\n".repeat(200)).unwrap();
    let pdf = out.join("main.pdf");
    std::fs::write(&pdf, "%PDF-1.4\n").unwrap();
    let mut app = app_with(&tex, false);
    let synctex = winc_preview::synctex::Synctex::parse(&sample(&tex, 1), &out);
    app.fill_latex_for_test(pdf, synctex);
    app.set_preview_mode(PreviewMode::Split);
    paint(&mut app);
    app.advance_pdf();
    let page = PageSize {
        width: 600.0,
        height: 800.0,
    };
    app.preview.pdf.fill_for_test(vec![page; 6], &[]);
    paint(&mut app);
    (app, tex)
}

/// 分栏预览的 PDF 默认跟随源码滚动；关闭后停在原处，`⇧` 双击源码时才滚动，重新开启后立即对齐。
#[test]
fn the_latex_preview_follows_the_source_unless_turned_off() {
    let (mut app, tex) = latex_split("latex-follow");
    let frame = |app: &mut App| {
        app.sync_latex_pdf();
        paint(app);
        app.pdf_reading().unwrap().0
    };
    let scroll = |app: &mut App, line: f64| {
        app.editor.active_mut().unwrap().scroll_line = line;
    };
    assert_eq!(frame(&mut app), 0);
    scroll(&mut app, 14.0);
    assert_eq!(frame(&mut app), 1);

    app.settings_toggle(winc_layout::Setting::LatexSyncScroll);
    scroll(&mut app, 0.0);
    assert_eq!(frame(&mut app), 1);
    double_click_line(&mut app, 1);
    assert_eq!(frame(&mut app), 0);
    assert_eq!(active_path(&app), tex);
    double_click_line(&mut app, 15);
    assert_eq!(frame(&mut app), 1);

    app.settings_toggle(winc_layout::Setting::LatexSyncScroll);
    assert_eq!(frame(&mut app), 0);
}

#[test]
fn the_wheel_zooms_the_latex_preview_while_the_command_key_is_held() {
    use winit::event::TouchPhase;

    let (mut app, _) = latex_split("latex-wheel-zoom");
    let (area, strip) = (app.preview.pdf.area, app.preview.pdf.strip.w);
    app.on_mouse_move(
        area.x + strip + (area.w - strip) / 2.0,
        area.y + area.h / 2.0,
    );
    app.pointer.modifiers = command_modifiers();
    app.on_wheel_event(MouseScrollDelta::LineDelta(0.0, 1.0), TouchPhase::Moved);
    assert_eq!(app.preview.pdf.zoom, 1.25);
    app.on_wheel_event(MouseScrollDelta::LineDelta(0.0, -1.0), TouchPhase::Moved);
    assert_eq!(app.preview.pdf.zoom, 1.0);
}

/// 分栏时最近一次点击在 PDF 上：用输入法输入或粘贴到源码后，键盘交还源码。
#[test]
fn text_entered_while_the_latex_preview_has_the_keyboard_returns_it_to_the_source() {
    let (mut app, _) = latex_split("latex-ime-focus");
    app.focus = Focus::Editor;
    app.preview.pdf.text.focused = true;
    app.on_ime(winit::event::Ime::Commit("中".into()));
    assert!(!app.preview.pdf.text.focused);

    app.preview.pdf.text.focused = true;
    app.set_clipboard("文".to_owned(), false);
    assert!(app.run_action(winc_keymap::Action::Paste));
    assert!(!app.preview.pdf.text.focused);
    let text = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(text.starts_with("中文text"), "{}", &text[..20]);
}
