# 动画预设

「效果和预设」面板的「* 动画预设」下面有三组：

- **After Effects 自带的预设**：装了 AE 才有，组名是 AE 的版本（例如「After Effects 2026」），按 AE 的文件夹分组。装了几个版本就有几组，旧版本里只列新版本没有的。BAE 只读这些文件，不复制也不修改。装好或卸载 AE 以后，用面板菜单的「刷新列表」更新。
- **BAE 内置的预设**：见下面的列表。
- **用户预设**：你自己存的，子文件夹也会列出来，`.ffx` 和 `.baepreset` 都行。这几个地方的都算：
  - 在 AE 里存的：「文档/Adobe/After Effects <版本>/User Presets」，每个版本都找，那个版本的 AE 已经卸载了也找。「文档」文件夹挪过地方、交给了 OneDrive 的，原来的地方也会看。
  - BAE 自己的 `Presets` 文件夹（选中一个预设，用面板菜单的「在资源管理器中显示」可以打开它在的文件夹）。

网上下载的 `.ffx` 放进上面任意一个文件夹就会列出来，不用重新打开 BAE。也可以不放：直接从资源管理器（访达）拖到图层上，或者先选图层，再用「动画 ▸ 将动画预设应用于…」选文件。还可以在「首选项 ▸ 插件和脚本文件夹」里添加放预设的文件夹。

双击把预设加到选中的图层，也可以拖到图层上。没有选中图层时，会新建一个图层再应用。第一个关键帧放在时间指示器的位置，和 AE 一样。搜索框能按预设名和文件夹名查找。

预设里有 BAE 还不支持的部分时，应用后会列出是哪些。

## BAE 内置的预设

BAE 内置动画预设（`crates/bae-ui-motion/src/presets/builtins.rs`）。在「效果和预设」面板或「动画 ▸ 浏览预设…」中应用。文件夹名沿用 AE 预设目录习惯，预设显示名有中文翻译。

### Adobe Express/In

- **柔焦入场**（Soft Focus Entrance）

### Adobe Express/Looping

- **光影渐变**（Light Drift）

### Adobe Express/Out

- **柔焦退场**（Soft Focus Exit）

### Backgrounds

- **缓动云层**（Slow Cloud Field）

### Behaviors

- **曝光渐亮**（Exposure Lift）

### Image - Creative

- **褪色银灰**（Faded Silver）

### Image - Special Effects

- **细颗粒**（Fine Grain）

### Image - Utilities

- **提亮中间调**（Midtone Lift）

### Legacy

- **柔和单色**（Soft Monochrome）

### Shapes/Backgrounds

- **纸张纹理**（Paper Texture）

### Shapes/Elements

- **柔化轮廓**（Soft Edge）

### Shapes/Sprites - Animated

- **径向显现**（Iris Reveal）

### Shapes/Sprites - Still

- **亮色点缀**（Bright Accent）

### Sound Effects

- **房间短延迟**（Room Slap）

### Synthetics

- **细烟**（Fine Smoke）

### Text/Animate In

- **文字渐清**（Type in Focus）

### Text/Animate Out

- **文字渐隐**（Soft Type Exit）

### Text/Blurs

- **墨迹晕开**（Ink Bloom）

### Text/Fill and Stroke

- **银灰字色**（Silver Lettering）

### Transitions - Dissolves

- **方格溶解**（Tile Dissolve）

### Transitions - Movement

- **钟面扫过**（Clock Sweep）

### Transitions - Wipes

- **斜向柔边擦除**（Feathered Diagonal）

用「动画 ▸ 保存动画预设…」可以把自己的预设存进「用户预设」文件夹。

