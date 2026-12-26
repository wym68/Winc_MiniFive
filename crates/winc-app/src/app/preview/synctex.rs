//! 源码与外部编译的 PDF 之间的跳转：读取已打开的 PDF 旁边的 `SyncTeX` 文件，按其中记录的输入文件
//! 确定 `.tex` 与 PDF 的对应关系。
//!
//! 读取、解析和查询在后台进行，每次跳转前核对文件是否改变，外部重新编译后使用新的对照。Winc 自己
//! 编译的预览见 [`super::latex`]。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use winc_backend::fs::{self, Stamp};
use winc_core::Lines;
use winc_editor::{DocumentId, PreviewKind, PreviewMode, Unsupported};
use winc_i18n::t;
use winc_preview::synctex::Synctex;
use winit::keyboard::ModifiersState;

use crate::app::tickets::Tickets;
use crate::app::{App, UserEvent};

/// 读好的一份对照，和读取时文件的大小、修改时间。
#[derive(Clone)]
struct Loaded {
    file: PathBuf,
    stamp: (u64, Option<Stamp>),
    map: Arc<Synctex>,
}

/// 一个 PDF 和它的对照；旁边没有可读的 `SyncTeX` 文件时为 `None`。
type Pdf = (PathBuf, Option<Loaded>);

/// 一次查询的结果。
enum Answer {
    /// PDF 的路径、页（从 0 起）和离页顶的距离（bp）。
    Pdf(PathBuf, usize, f32),
    /// 源文件的路径和行（从 1 起）。
    Source(PathBuf, usize),
    /// PDF 旁边没有可读的 `SyncTeX` 文件。
    NoSynctex,
    /// 打开的 PDF 都不包含这个源文件。
    NoPdf,
    /// 源文件参与了编译，但这一行在 PDF 中没有内容，例如导言区引入的文件。
    NoPlace,
    /// 这个位置没有对应的源码，或源文件不存在。
    NoSource,
}

/// 后台完成的查询：代号、读到的对照和结果。
type Done = (u64, Vec<Pdf>, Answer);

/// 打开的各 PDF 的对照，各窗格共用。
pub(crate) struct SynctexTabs {
    /// 各 PDF 最近一次读到的对照。
    known: HashMap<PathBuf, Loaded>,
    /// 连续跳转时只执行最后一次。
    tickets: Tickets<()>,
    sender: mpsc::Sender<Done>,
    receiver: mpsc::Receiver<Done>,
}

impl Default for SynctexTabs {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        SynctexTabs {
            known: HashMap::new(),
            tickets: Tickets::default(),
            sender,
            receiver,
        }
    }
}

/// `doc` 是否是 PDF 标签；恢复会话后尚未读取的标签按扩展名判断。
fn is_pdf(doc: &winc_editor::Document) -> bool {
    doc.unsupported == Some(Unsupported::Pdf)
        || doc.is_pending()
            && (doc.path.as_deref().and_then(Path::extension))
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// 读取 `pdf` 旁边的对照；文件与 `known` 读取时相同时直接使用 `known`。
fn read(pdf: &Path, known: Option<Loaded>) -> Option<Loaded> {
    ["synctex.gz", "synctex"].iter().find_map(|extension| {
        let file = pdf.with_extension(extension);
        let meta = fs::metadata(&file).ok().filter(|m| m.is_file())?;
        let stamp = (meta.len, meta.modified);
        if let Some(known) = &known
            && known.file == file
            && known.stamp == stamp
        {
            return Some(known.clone());
        }
        let bytes = fs::read(&file).ok()?;
        let map = Synctex::read(&bytes, pdf.parent()?, winc_editor::encoding::region())?;
        Some(Loaded {
            file,
            stamp,
            map: Arc::new(map),
        })
    })
}

/// 返回 `map` 中与源文件 `source` 相同的输入文件，按其中的写法。
///
/// 路径不相等时，只对文件名相同的解析符号链接后再比较。
fn input_of(map: &Synctex, source: &Path) -> Option<PathBuf> {
    if let Some(input) = map.inputs().find(|input| *input == source) {
        return Some(input.to_path_buf());
    }
    let real = winc_config::files::canonicalize(source).ok()?;
    map.inputs()
        .filter(|input| input.file_name() == source.file_name())
        .find(|input| winc_config::files::canonicalize(input).is_ok_and(|p| p == real))
        .map(Path::to_path_buf)
}

/// 在 `pdfs` 中依次查找源文件 `source` 第 `line` 行（从 1 起）的位置。
fn find_pdf(source: &Path, line: usize, pdfs: &[Pdf]) -> Answer {
    let mut failure = Answer::NoSynctex;
    for (pdf, loaded) in pdfs {
        let Some(loaded) = loaded else {
            continue;
        };
        let Some(input) = input_of(&loaded.map, source) else {
            if matches!(failure, Answer::NoSynctex) {
                failure = Answer::NoPdf;
            }
            continue;
        };
        if let Some((page, _, v)) = loaded.map.forward(&input, line) {
            return Answer::Pdf(pdf.clone(), page, v);
        }
        failure = Answer::NoPlace;
    }
    failure
}

/// 查找 PDF 第 `page` 页（从 0 起）(`h`, `v`) 处（bp）的源码。
fn find_source((page, h, v): (usize, f32, f32), pdfs: &[Pdf]) -> Answer {
    let Some(loaded) = pdfs.first().and_then(|(_, loaded)| loaded.as_ref()) else {
        return Answer::NoSynctex;
    };
    match loaded.map.inverse(page, h, v) {
        Some((file, line)) if fs::is_file(&file) => Answer::Source(file, line),
        _ => Answer::NoSource,
    }
}

impl App {
    /// 当前标签是本机的 PDF 文件时返回它的路径。
    pub(in crate::app) fn local_pdf(&self) -> Option<PathBuf> {
        let doc = self.editor.active()?;
        let path = doc.path.as_ref()?;
        (doc.unsupported == Some(Unsupported::Pdf) && !winc_backend::is_remote(path))
            .then(|| path.clone())
    }

    /// 当前标签是本机的 LaTeX 源文件时返回文档和路径。
    fn local_tex(&self) -> Option<(DocumentId, PathBuf)> {
        let doc = self.editor.active()?;
        let path = doc.path.as_ref()?;
        (doc.preview_kind() == Some(PreviewKind::Latex) && !winc_backend::is_remote(path))
            .then(|| (doc.id, path.clone()))
    }

    /// 是否只按住了 `⇧`。
    pub(in crate::app) fn only_shift_held(&self) -> bool {
        self.pointer.modifiers == ModifiersState::SHIFT
    }

    /// 在窗口坐标 (`x`, `y`) 处按下是否用于回到源码：Winc 编译的预览上按住 `⌘`（其他平台上为
    /// `Ctrl`），独立的 PDF 标签上按住 `⇧`。
    pub(in crate::app) fn on_pdf_source(&self, x: f32, y: f32) -> bool {
        let pdf = &self.preview.pdf;
        pdf.area.contains(x, y)
            && (self.command_held() && self.latex_pdf().is_some()
                || self.only_shift_held()
                    && self.local_pdf().is_some()
                    && !pdf.strip.contains(x, y))
    }

    /// 打开的本机 PDF：正显示在其他窗格中的在前，其余按最近使用的先后。
    fn open_pdfs(&self) -> Vec<Pdf> {
        let recent = self.tab_switch.recent();
        let mut found: Vec<(bool, usize, &PathBuf)> = (self.editor.documents.iter())
            .filter(|d| is_pdf(d))
            .filter_map(|d| {
                let path = d.path.as_ref().filter(|p| !winc_backend::is_remote(p))?;
                let shown = (self.editor.panes.others.iter()).any(|p| p.active == Some(d.id));
                let rank = recent.iter().position(|&id| id == d.id);
                Some((!shown, rank.unwrap_or(usize::MAX), path))
            })
            .collect();
        found.sort();
        let known = &self.preview.synctex.known;
        (found.into_iter())
            .map(|(_, _, path)| (path.clone(), known.get(path).cloned()))
            .collect()
    }

    /// 丢弃已关闭的 PDF 的对照；每次空闲时调用。
    pub(in crate::app) fn forget_closed_synctex(&mut self) {
        let documents = &self.editor.documents;
        (self.preview.synctex.known)
            .retain(|path, _| documents.iter().any(|d| d.path.as_ref() == Some(path)));
    }

    /// 从当前 `.tex` 的位置 `pos`（字符偏移）跳到 PDF：分栏预览没有跟随源码时为右侧的 PDF，否则为
    /// 打开的 PDF 标签。当前标签不是本机的 `.tex`，或没有打开
    /// PDF 时返回 `false`。
    pub(in crate::app) fn synctex_from_source(&mut self, pos: usize) -> bool {
        let Some((_, source)) = self.local_tex() else {
            return false;
        };
        let Some(doc) = self.editor.active() else {
            return false;
        };
        let line = doc.text().pos_to_line_col(pos).0 + 1;
        if self.latex_pdf_from_source(&source, line) {
            return true;
        }
        let pdfs = self.open_pdfs();
        if pdfs.is_empty() {
            return false;
        }
        self.query_synctex(pdfs, move |pdfs| find_pdf(&source, line, pdfs));
        true
    }

    /// 从当前 PDF 标签的窗口坐标 (`x`, `y`) 跳到源码。
    pub(in crate::app) fn synctex_from_pdf(&mut self, x: f32, y: f32) {
        if let (Some(pdf), Some(at)) = (self.local_pdf(), self.preview.pdf.point_at(x, y)) {
            self.source_from_pdf(pdf, at);
        }
    }

    /// 跳到 `pdf` 上 `at`（页、横、纵）处的源码。
    pub(in crate::app) fn source_from_pdf(&mut self, pdf: PathBuf, at: (usize, f32, f32)) {
        let known = self.preview.synctex.known.get(&pdf).cloned();
        self.query_synctex(vec![(pdf, known)], move |pdfs| find_source(at, pdfs));
    }

    /// 在后台核对 `pdfs` 的对照，用 `find` 查询后送回结果。
    fn query_synctex(
        &mut self,
        pdfs: Vec<Pdf>,
        find: impl FnOnce(&[Pdf]) -> Answer + Send + 'static,
    ) {
        let proxy = self.link.proxy.clone();
        let synctex = &mut self.preview.synctex;
        let (ticket, sender) = (synctex.tickets.issue(()), synctex.sender.clone());
        winc_editor::background::spawn_blocking(move || {
            let pdfs: Vec<Pdf> = (pdfs.into_iter())
                .map(|(pdf, known)| {
                    let loaded = read(&pdf, known);
                    (pdf, loaded)
                })
                .collect();
            let answer = find(&pdfs);
            if sender.send((ticket, pdfs, answer)).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::Synctex);
            }
        });
    }

    /// 收下后台的结果并跳转。只由事件调用，不在绘制中调用：跳转会切换窗格。
    pub(in crate::app) fn poll_synctex(&mut self) {
        while let Ok((ticket, pdfs, answer)) = self.preview.synctex.receiver.try_recv() {
            for (pdf, loaded) in pdfs {
                self.remember_synctex(pdf, loaded);
            }
            if self.preview.synctex.tickets.redeem(&(), ticket) {
                self.follow_synctex(answer);
            }
        }
    }

    /// 记下 `pdf` 的对照。
    fn remember_synctex(&mut self, pdf: PathBuf, loaded: Option<Loaded>) {
        let open = (self.editor.documents.iter()).any(|d| d.path.as_ref() == Some(&pdf));
        let known = &mut self.preview.synctex.known;
        match loaded.filter(|_| open) {
            Some(loaded) => drop(known.insert(pdf, loaded)),
            None => drop(known.remove(&pdf)),
        }
    }

    /// 跳到查询的结果，没有结果时在状态栏说明原因。
    fn follow_synctex(&mut self, answer: Answer) {
        match answer {
            Answer::Pdf(path, page, v) => {
                // 查询期间关闭了的 PDF 不再打开。
                if self.show_tab(&path) {
                    self.preview.pdf.goto = Some((path, page, v));
                    self.request_redraw();
                }
            }
            Answer::Source(file, line) => {
                let file = self.editor.document_path(&file);
                if !self.show_tab(&file) {
                    self.leave_pdf_pane();
                    self.open_path_then(&file, |_| {});
                }
                // 只看预览时看不到源码。
                self.when_loaded(|app| {
                    let mode = app.editor.active().map(|d| d.preview_mode());
                    if mode == Some(PreviewMode::Preview) {
                        app.set_preview_mode(PreviewMode::Split);
                    }
                });
                self.show_source_line(&file, line);
            }
            Answer::NoSynctex => self.flash(t!("synctex-missing")),
            Answer::NoPdf => self.flash(t!("synctex-no-pdf")),
            Answer::NoPlace => self.flash(t!("synctex-no-place")),
            Answer::NoSource => self.flash(t!("synctex-no-source")),
        }
    }

    /// 分栏时从显示 PDF 的窗格换到其他窗格，使新打开的源文件不盖住 PDF：优先换到显示着 LaTeX
    /// 源文件的窗格。
    fn leave_pdf_pane(&mut self) {
        if self.local_pdf().is_none() {
            return;
        }
        let others = &self.editor.panes.others;
        let tex = others.iter().find(|p| {
            (p.active.and_then(|id| self.editor.document(id)))
                .is_some_and(|d| d.preview_kind() == Some(PreviewKind::Latex))
        });
        if let Some(pane) = tex.or(others.first()).map(|p| p.id) {
            self.focus_pane(pane);
        }
    }

    /// 切到文件 `path` 的标签，返回它是否打开着：优先切到正显示它的窗格，其次是前台窗格中的标签，
    /// 最后是其他窗格中的标签。
    pub(in crate::app) fn show_tab(&mut self, path: &Path) -> bool {
        let mut docs = self.editor.documents.iter();
        let Some(id) = (docs.find(|d| d.path.as_deref() == Some(path))).map(|d| d.id) else {
            return false;
        };
        if self.editor.active().map(|d| d.id) == Some(id) {
            return true;
        }
        let others = &self.editor.panes.others;
        let shown = others.iter().find(|p| p.active == Some(id));
        let pane = match shown {
            None if self.tab_index(id).is_none() => others.iter().find(|p| p.tabs.contains(&id)),
            shown => shown,
        };
        if let Some(pane) = pane.map(|p| p.id) {
            self.focus_pane(pane);
        }
        if self.editor.active().map(|d| d.id) != Some(id)
            && let Some(index) = self.editor.index_of(id)
        {
            self.activate_tab(index);
        }
        true
    }

    /// 测试中等后台的查询完成并跳转。
    #[cfg(test)]
    pub(in crate::app) fn wait_for_synctex(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.preview.synctex.tickets.is_waiting(&()) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.poll_synctex();
        }
    }
}
