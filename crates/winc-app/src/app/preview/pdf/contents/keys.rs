//! PDF 目录的键盘操作：在条目之间移动、展开收起、跳转，以及目录搜索框中的按键。

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use crate::app::{App, Focus, outline_has_children};

impl App {
    /// 焦点在目录上时按下 `key`：上下键在条目之间移动，左右键收起、展开或移到上级、下级，回车
    /// 跳转，`Esc` 把焦点还给编辑区。翻页键和空格仍滚动正文。
    pub(in crate::app) fn pdf_contents_key(&mut self, key: &Key) {
        let Key::Named(named) = key else {
            return;
        };
        match named {
            NamedKey::Escape => {
                self.preview.pdf.text.focused = false;
                self.set_focus(Focus::Editor);
                self.request_redraw();
                return;
            }
            NamedKey::PageUp | NamedKey::PageDown | NamedKey::Space => {
                self.preview.pdf.contents.selected = None;
                self.pdf_scroll_key(key);
                return;
            }
            _ => {}
        }
        let rows = self.preview.pdf.contents.rows();
        // 读到的位置在第一个条目之前时没有突出显示的条目，从第一行开始。
        let Some(at) = self.pdf_contents_highlight(&rows).or(rows.first().copied()) else {
            return;
        };
        let row = rows.iter().position(|&i| i == at).unwrap_or(0);
        let contents = &mut self.preview.pdf.contents;
        let depth = contents.items[at].depth;
        // 过滤时忽略收起状态，左右键只移动。
        let folds = !contents.filtering() && outline_has_children(&contents.items, at);
        let target = match named {
            NamedKey::ArrowUp => rows.get(row.wrapping_sub(1)).copied(),
            NamedKey::ArrowDown => rows.get(row + 1).copied(),
            NamedKey::Home => rows.first().copied(),
            NamedKey::End => rows.last().copied(),
            NamedKey::ArrowLeft if folds && !contents.is_collapsed(at) => {
                contents.toggle(at);
                Some(at)
            }
            NamedKey::ArrowLeft => {
                let above = rows[..row].iter().rev().copied();
                above.into_iter().find(|&i| contents.items[i].depth < depth)
            }
            NamedKey::ArrowRight if folds && contents.is_collapsed(at) => {
                contents.toggle(at);
                Some(at)
            }
            NamedKey::ArrowRight => {
                let next = rows.get(row + 1).copied();
                next.filter(|&i| contents.items[i].depth > depth)
            }
            NamedKey::Enter => {
                self.jump_to_pdf_contents(at);
                Some(at)
            }
            _ => None,
        };
        if target.is_some() {
            self.preview.pdf.contents.selected = target;
            self.request_redraw();
        }
    }

    /// 目录搜索框中的按键：`↓` 移到列表，`Enter` 跳转到第一个匹配的条目，`Esc` 先清空文字、再把
    /// 焦点还给编辑区；其余按输入框处理。
    pub(in crate::app) fn on_key_pdf_search(&mut self, event: &KeyEvent, base: &str, cmd: bool) {
        if !self.pdf_search_key(&event.logical_key) {
            self.on_key_field(event, base, cmd);
        }
    }

    /// 处理目录搜索框中不属于输入的按键 `key`，返回是否已处理。
    pub(in crate::app) fn pdf_search_key(&mut self, key: &Key) -> bool {
        let contents = &self.preview.pdf.contents;
        match key {
            Key::Named(NamedKey::Escape) if !contents.filter.text().is_empty() => {
                self.edit_field(|f| {
                    f.set_text("");
                    true
                });
            }
            Key::Named(NamedKey::Escape) => {
                self.preview.pdf.text.focused = false;
                self.set_focus(Focus::Editor);
            }
            Key::Named(NamedKey::ArrowDown) => self.set_focus(Focus::PdfContents),
            Key::Named(NamedKey::Enter) => {
                if let Some(i) = contents.selected {
                    self.jump_to_pdf_contents(i);
                    self.set_focus(Focus::PdfContents);
                }
            }
            _ => return false,
        }
        self.request_redraw();
        true
    }

    /// 目录搜索框中的文字变了：选中第一个匹配的条目，列表回到开头；清空后回到当前读到的条目。
    pub(in crate::app) fn pdf_contents_filter_changed(&mut self) {
        let pdf = &mut self.preview.pdf;
        pdf.contents.apply_filter();
        pdf.strip_scroll = 0.0;
        self.request_redraw();
    }
}
