//! PDF 预览的选项。

/// 打开 PDF 时的缩放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfZoom {
    /// 适应宽度时大小的百分比，100 即适应宽度。
    Percent(u16),
    /// 上次使用的缩放，重启后沿用。
    Last,
}

impl Default for PdfZoom {
    fn default() -> Self {
        Self::Percent(100)
    }
}

impl PdfZoom {
    /// 百分比的允许范围。
    pub const RANGE: std::ops::RangeInclusive<f64> = 50.0..=200.0;

    /// 设置菜单中的各项，按显示的顺序排列。
    pub const CHOICES: [Self; 8] = [
        Self::Percent(100),
        Self::Last,
        Self::Percent(50),
        Self::Percent(67),
        Self::Percent(80),
        Self::Percent(125),
        Self::Percent(150),
        Self::Percent(200),
    ];
}
