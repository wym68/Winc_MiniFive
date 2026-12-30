# 随仓库保存的依赖

## cpui-render

[CPUI](https://github.com/DEEIX-AI/cpui) 渲染层 `cpui-render` 0.4.3 的修改副本，取自 crates.io，
按 Apache License 2.0 使用（见 `cpui-render/LICENSE` 与 `cpui-render/NOTICE`）。根目录
`Cargo.toml` 的 `[patch.crates-io]` 用它替换 crates.io 上的同一版本。

与原版的差别：

- 新增 `Renderer::set_background_opacity`：窗口保留透明通道时，窗口背景、底色矩形和
  `Frame::surface` 类的填充先叠上背景图，再按给定的不透明度整体写入，覆盖下方已有的像素，
  因此层层叠放时不会越叠越深。没有设置时与原版的绘制结果相同。
- 修改的文件：`src/renderer.rs`、`src/draw/canvas.rs`、`src/draw/canvas/wall.rs`、
  `src/draw/frame.rs`、`src/draw/frame/effects.rs`，各文件首行有标注。
- 新增测试 `tests/backing.rs`，并在它的 `Cargo.toml` 中登记；用
  `cargo test -p cpui-render --test backing` 运行，不包含在 `cargo test --workspace` 中。
- 没有保留发布包中的 `Cargo.lock` 和 `Cargo.toml.orig`。

升级 `cpui-render` 时须把以上修改移到新版本：根目录 `Cargo.toml` 要求的版本高于这份副本时，
Cargo 只给出警告并改用 crates.io 上的原版，随后因缺少 `set_background_opacity` 而编译失败。
