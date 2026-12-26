//! Windows 上用 poppler 的 `pdftotext` 读出 PDF 各页的文字和位置：`Windows.Data.Pdf` 只能渲染页面。
//!
//! 程序由用户安装，从 `PATH` 中查找。Xpdf 也有同名的程序，但不支持 `-bbox-layout`，按版本信息
//! 排除。内存中的 PDF 先写进临时文件，由文档和读取文字的入口共同持有，都释放后删除。

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use winc_i18n::t;

use super::super::{PageSize, PageText, TextReader};

/// 读取 `pdftotext` 一次输出的字节数上限。
const MAX_TEXT: u64 = 64 << 20;

/// 启动命令行程序时不弹出控制台窗口。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 各文档的临时文件的路径。[`remove_temporary`] 之后为 `None`，不再创建临时文件。
static TEMPORARY: Mutex<Option<Vec<PathBuf>>> = Mutex::new(Some(Vec::new()));

/// 找到的 poppler 的 `pdftotext`；没有找到时不记录，安装后重新打开文档即可使用。
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// 删除所有文档的临时文件，之后打开的文档不能读取文字。
pub(in crate::pdf) fn remove_temporary() {
    let mut paths = TEMPORARY.lock().unwrap_or_else(PoisonError::into_inner);
    for path in paths.take().into_iter().flatten() {
        let _ = winc_backend::fs::remove_file(&path);
    }
}

/// 交给 `pdftotext` 的 PDF 文件。
pub(super) struct File {
    path: PathBuf,
    /// `path` 是否是由内存中的内容写成的临时文件，是时随之删除。
    temporary: bool,
}

impl File {
    /// 直接读取 `path`。
    pub(super) fn original(path: &Path) -> File {
        File {
            path: path.to_owned(),
            temporary: false,
        }
    }

    /// 把 `bytes` 写进临时文件；没有安装 `pdftotext` 或写入失败时返回给用户看的原因。
    pub(super) fn copy(bytes: &[u8]) -> Result<File, String> {
        if installed().is_empty() {
            return Err(t!("preview-pdf-text-needs-poppler-windows").to_owned());
        }
        let failed = || t!("preview-pdf-text-failed").to_owned();
        // 创建和登记之间不释放锁，退出时不会漏掉刚创建的文件。
        let mut paths = TEMPORARY.lock().unwrap_or_else(PoisonError::into_inner);
        let live = paths.as_mut().ok_or_else(failed)?;
        let (path, mut out) =
            winc_backend::local::create_temporary(&std::env::temp_dir(), "pdf", true)
                .map_err(|_| failed())?;
        live.push(path.clone());
        drop(paths);
        // 先建立持有者再写入：写入失败时临时文件随之删除。
        let file = File {
            path,
            temporary: true,
        };
        let written = out.write_all(bytes);
        drop(out);
        written.map_err(|_| failed())?;
        Ok(file)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        if self.temporary {
            let _ = winc_backend::fs::remove_file(&self.path);
            let mut paths = TEMPORARY.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(paths) = paths.as_mut() {
                paths.retain(|path| *path != self.path);
            }
        }
    }
}

/// 返回读取 `file` 各页文字的函数，可以交给其他线程；`sizes` 为各页显示时的大小。
pub(super) fn reader(file: Arc<Result<File, String>>, sizes: Vec<PageSize>) -> TextReader {
    Box::new(move |pages| {
        let failed = || t!("preview-pdf-text-failed").to_owned();
        let file = file.as_ref().as_ref().map_err(String::clone)?;
        let sizes = sizes.get(pages.clone()).ok_or_else(failed)?;
        let program = match PROGRAM.get() {
            Some(program) => program,
            None => {
                let found = choose(&installed())?;
                PROGRAM.get_or_init(|| found)
            }
        };
        let mut command = tool(program);
        command
            .args(["-f", &(pages.start + 1).to_string()])
            .args(["-l", &pages.end.to_string()])
            .args(["-cropbox", "-bbox-layout", "-enc", "UTF-8"]);
        match (file.path.parent(), file.path.file_name()) {
            // 临时文件只传文件名：目录中有非 ASCII 字符时，不受程序解读命令行所用编码的影响。
            (Some(dir), Some(name)) if file.temporary => command.current_dir(dir).arg(name),
            _ => command.arg(&file.path),
        };
        command.arg("-").stderr(Stdio::null());
        let mut running = Running(command.spawn().map_err(|_| failed())?);
        let mut out = Vec::new();
        let stdout = running.0.stdout.take().ok_or_else(failed)?;
        (stdout.take(MAX_TEXT + 1).read_to_end(&mut out)).map_err(|_| failed())?;
        if out.len() as u64 > MAX_TEXT || !running.0.wait().is_ok_and(|status| status.success()) {
            return Err(failed());
        }
        PageText::parse(&String::from_utf8_lossy(&out), sizes).ok_or_else(failed)
    })
}

/// `PATH` 中的各个 `pdftotext.exe`，按查找的先后排列。
fn installed() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("pdftotext.exe"))
        .filter(|program| winc_backend::fs::is_file(program))
        .collect()
}

/// 从 `programs` 中选出第一个 poppler 的版本；没有时返回给用户看的原因。
pub(super) fn choose(programs: &[PathBuf]) -> Result<PathBuf, String> {
    let poppler = |program: &&PathBuf| {
        // 版本信息写在标准错误中。
        let output = tool(program).arg("-v").output();
        output.is_ok_and(|out| {
            String::from_utf8_lossy(&out.stderr)
                .to_lowercase()
                .contains("poppler")
        })
    };
    if let Some(program) = programs.iter().find(poppler) {
        return Ok(program.clone());
    }
    Err(match programs.is_empty() {
        true => t!("preview-pdf-text-needs-poppler-windows"),
        false => t!("preview-pdf-text-wrong-program"),
    }
    .to_owned())
}

/// 在后台运行 `program` 的命令，可以读取标准输出。
fn tool(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// 运行中的程序。释放时结束并回收子进程，读取出错提前返回时不留下子进程。
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
