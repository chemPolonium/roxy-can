# canvat 代码编辑器能力建议

面向 `roxy-can` 从 Web/CodeMirror 6 迁移到 `canvat` 原生窗口的评估稿。

- 评估基线：`canvat` `v0.6.0`（`98fc104`）
- 目标项目：`roxy-can`（原 Web/CodeMirror 6 编辑器已随 Web 宿主一起移除；当前实现为 `src/native/scripts.rs` + `src/native/scripts_language.rs`）
- 状态（2026-12-22）：`canvat` `v0.7.0` 实现了通用编辑器核心（`CodeEditorState` / `CodeLanguage` / `SimpleLanguage` / `CodeEditorStyle` / 补全与签名弹层 / 搜索替换 / 断点与诊断），`v0.8.0` 增补表格交替行、离屏 PNG 渲染与像素文字层，`v0.9.0` 增补统一像素矢量条 `BarStyle` / `BarSegment` 并让全部滚动条委托它，`v0.10.0` 增补 `ThemePalette` / `Theme` 统一色板，`v0.10.1` 完善菜单选中整行高亮与 `MenuItem::section` 分组标题，`v0.10.2` 补齐 `CommandPaletteState` 滚轮滚动与公开 `refilter`，`v0.10.3` 统一列表/表格滚轮步长并补全 `ListState` 鼠标控制，`v0.10.4` 新增 `SelectFolderDialog` 文件夹选择器，`v0.10.5` 增加默认开启的边界规则层表格竖线，`v0.10.6` 增加表格列宽调整指针形状与光标复位 API，`v0.10.7` 让表格竖线默认只画表头（`vertical_body_lines` 默认 `false`），`v0.10.8` 增加窗口全屏/非整格留白背景色 API，`v0.10.9` 修复表格 `set_row_count` 重复同步把滚动位置钉回选中行，`v0.10.10` 新增 `TableState::row_span_rect` 支持展开子行跨列渲染，`v0.10.11` 修复菜单栏与下拉菜单移开鼠标后悬停高亮残留，`v0.10.12` 修复 `SelectState` 占位文字背景与字段有效背景不一致，`v0.10.13` 新增 `MenuState::clear_highlight` 避免顶栏菜单悬停切换时首项闪亮；roxy-can 侧的 Scripts 窗口、`.rxcan` 适配器、Values/Panel 进度条、回放进度轨/分析进度、矢量滚动条、菜单栏、分隔条、确认弹窗、选择器、列表滚动、文件夹选择、按钮与全部界面主题均已接入。
- 目的：确定 canvat 需要补齐哪些编辑器原语，以及 roxy-can 侧应保留哪些业务/语言逻辑

## 结论摘要

建议在 canvat 中新增一个**网格优先、零第三方依赖的 `editor` 模块**，提供类似 CodeMirror 的状态机与渲染辅助，而不是直接嵌入某个 GUI 框架的编辑器控件：

- 编辑状态：多行文本、Unicode/CJK 光标、选区、剪贴板、IME 组合、撤销/重做、行操作；
- 编辑器视图：行号 gutter、当前行高亮、断点 gutter、折叠、语法高亮、搜索/替换、诊断/调试行、完成弹窗与签名提示；
- 语言相关逻辑通过 `CodeLanguage` / `CompletionProvider` 一类 trait 由 roxy-can 注入，canvat 不硬编码 `.rxcan` 语法、DBC 消息或目录数据；
- 复用 canvat 已有的 `View`、`Style`、`ScrollAreaState`、`LayerStack`、`TextInputState`、`Theme`、`WindowConfig` 与原生 Direct2D/DirectWrite 后端；
- 分阶段实现：先覆盖 roxy-can 当前 CodeMirror 的实际能力，再补多光标、软换行、正则搜索等增强项。

不建议把 CodeMirror/WebView 嵌入 canvat，也不建议依赖 `egui`/`iced`/`gpui` 等整套 GUI 框架的文本编辑器：它们会破坏 canvat 的字符格优先模型和原生 Direct2D + DirectWrite 路线。

## roxy-can 当前 CodeMirror 能力基线

原 Web/CodeMirror 实现的功能基线（迁移时逐项对照，现已接入原生编辑器核心）：

### 编辑与键位

- 多行文本编辑、Unicode/CJK 字符（canvat 已有簇级光标/宽字符处理基础）
- 选择、拖拽选择、双击选词、复制/剪切/粘贴
- 4 空格缩进、括号后自动缩进、输入 `}` 自动反缩进、`Shift+Tab` 反缩进
- `Tab` 优先接受补全，否则缩进；`Alt+/` 显式打开补全；`Enter` 接受补全
- `Ctrl+S` 触发保存/应用（具体语义由应用决定）
- 括号/引号自动配对、Backspace 删除缩进/配对
- `Ctrl+/` 注释/取消注释当前行
- `Alt+↑/↓` 移动当前行，`Shift+Alt+↓` 复制当前行
- 多选（`allowMultipleSelections`）
- 撤销/重做（`history`）
- 搜索/替换面板（`Ctrl+F`、查找下一个/上一个、替换、全选匹配高亮）
- 占位提示 `on start { … }`

### 视图与 gutter

- 行号、当前行高亮、当前行号高亮
- 断点 gutter：点击或 `F9` 切换断点
- 调试行背景/边框高亮；编译/检查问题行高亮
- 折叠 gutter：行尾 `{` 的块折叠（跳过字符串/注释），折叠占位符
- 括号匹配、自动闭合、特殊字符显示、选区匹配高亮
- 深色/浅色主题（跟随应用 `Theme`）
- 光标位置变化回调（用于在光标旁显示函数签名提示）
- `revealLine(line, column)`：跳转到诊断/调试/测试行并滚动到可见

### 语法与补全（`.rxcan` 语言相关）

- 词法高亮：注释（`//`、`/* */`）、字符串（`"`/`'`）、数字（十进制/浮点/十六进制）、关键字、函数调用、变量、运算符、括号
- 上下文相关补全（`scriptCompletions.ts`）：
  - `on` 之后的事件词（`start`/`stop`/`panel_action`/`message`/`extended`/`timer`/`errorFrame`/`fr`）
  - `on message <名称>` 的当前通道 DBC/ARXML 消息名
  - `frame(...)` 的 `Bus.Frame` / `"Frame Name"` 路径
  - `Message.`、`Message["…"]`、`FR0.`、`ETH0.Frame.`、`this.`、`node.` 字段
  - `frame` 实例变量/函数参数的点号信号补全（`frameOrigins`）
  - 内建函数、派生信号 `derived("…")`、系统变量 `sys_get`/`sys_set`
  - 当前作用域 `let`/`fn`/参数等局部符号
- 函数调用签名提示：`callAtCaret` + `signatureArgs`，根据光标所在实参高亮当前参数
- 静态检查问题定位：`ScriptError { line, col: Option<u32>, msg }`
- 调试：断点行、暂停行、调用栈/局部变量/全局变量（调试面板本身由应用绘制）
- 测试列表点击跳转到测试行

### 外层 Scripts 窗口（应用层，不属于通用编辑器核心）

- 脚本列表、名称/总线/绑定节点、Enabled 开关
- Check / Apply / Revert / Load / Save / Save As / Template
- 调试工具栏：Continue / Step / Pause / Stop / Restart
- 检查摘要（handlers / sends / receives）、问题条、测试结果、日志
- 全屏 Expand/Collapse；`Esc` 优先级：搜索/补全弹层 → 全屏 → 关闭弹窗
- 编辑器帮助弹窗

## 现有 Rust 方案评估

| 方案 | 能否直接用 | 评估 |
|---|---|---|
| 扩展现有 `TextInputState` | 部分可复用 | 已有 Unicode 簇、选区、复制/剪切/粘贴、IME、软换行、视口滚动、`render`；缺少撤销/重做、行号/gutter、语法高亮、折叠、搜索、补全、诊断/断点、行操作、多光标。适合作为底层编辑内核的基础。 |
| `egui` / `iced` / `gpui` / `zed` editor | 不建议 | 都是完整 GUI/渲染框架，无法嵌入 canvat 的字符格 `Buffer`/`View`；引入后与零依赖核心、Direct2D + DirectWrite 原生路线冲突。可借鉴交互语义，但不作为依赖。 |
| `tui-textarea` / `tui-input` / `ratatui` | 可借鉴 | 同为字符网格编辑器模型，交互和渲染思路接近；但绑定终端后端/独立控件树，不能直接用 canvat 的 `View`、规则线、矢量滚动条和原生主题。 |
| `ropey` / `xi-rope` | 可选 | Rope 数据结构适合超大文件，但 `.rxcan` 脚本通常很小；核心保持零依赖，先用按行 `Vec<String>` + 行索引即可，后续需要再作为可选 feature。 |
| `syntect` / `tree-sitter` | 可选 | 成熟高亮/解析方案，但会增加依赖；roxy-can 已有 Rust 词法/语法/编译器和目录模型，建议由 roxy-can 实现 canvat 的语言 trait，canvat 核心只提供轻量 `SimpleLanguage` 词法器和 trait。未来可为通用语言加可选 feature。 |
| `cosmic-text` / `swash` / `unicode-segmentation` | 不需要 | 文本整形/簇切分 canvat 已有基础，渲染走 DirectWrite；核心保持零依赖。 |
| WebView2/CEF 嵌入 CodeMirror | 不建议 | 最省事但引入浏览器运行时、Web 资源打包、焦点/IME/DPI/事件双栈，违背原生迁移目标。 |

**推荐路线：新增 `canvat::editor`（纯 Rust 状态 + `View` 渲染 + 语言 trait），零第三方依赖。**

## 推荐架构与职责划分

### canvat 负责（通用能力）

- 文档模型：按行存储 + 光标/选区（字符索引与 1-based 行列互转）
- 编辑事务：插入/删除/替换选区/缩进/反缩进/移动行/复制行/注释切换/自动配对
- 撤销/重做栈与保存点（dirty 状态可由应用维护或查询）
- 输入：键位处理、IME 组合文本内联显示、剪贴板 API、鼠标点击/拖拽/双击选词/gutter 点击/滚轮
- 渲染：行号 gutter、当前行、选区、光标、折叠占位、搜索匹配、诊断/调试/断点样式、补全弹窗、签名提示
- 搜索/替换状态与匹配计算（先字面量 + 大小写/整词；正则可作为可选增强）
- 折叠状态、诊断/断点/debug line/issue line 的存储与显示
- 视口滚动与 `reveal(line, col)`；与 canvat 的滚动条/鼠标捕获/overlay 协同
- 语言扩展接口（trait）和通用简单语言配置

### roxy-can 负责（业务/语言相关）

- `.rxcan` 的 Rust 词法/解析/检查适配器（可复用 `src/script/lexer.rs` / `parser.rs` / `compiler.rs`）
- 补全候选生成：DBC/ARXML catalog、派生信号、系统变量、`frameOrigins`、局部符号、事件词
- 函数签名帮助数据与当前参数判断
- 诊断/测试/调试数据转换为编辑器 `Diagnostic` / `breakpoint` / `debug line`
- ScriptsModal 外壳：脚本列表、Check/Apply/Save/Load/Template、调试面板、测试/日志
- 主题配色映射（把 roxy-can dark/light 配色映射到 `CodeEditorStyle`）
- 文件对话框、命令发送、后端调试控制

### 关键接口草图（可调整）

```rust
// 位置约定：1-based line；col 为行内 Unicode scalar 序号（与 roxy-can ScriptError 对齐），
// 渲染时再换算成显示列（tab 展开、CJK 宽 2 格）。
pub struct LineCol {
    pub line: u32,
    pub col: u32,
}

pub struct Diagnostic {
    pub line: u32,
    pub col: Option<u32>,
    pub end_col: Option<u32>,
    pub severity: DiagnosticSeverity,
    pub message: String,
}

pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub insert: String,
    /// 插入后光标相对 insert 起点的字符偏移
    pub caret: usize,
    pub rank: i32,
}

pub struct CompletionResult {
    /// 替换范围（文档字符索引或行列）
    pub start: usize,
    pub end: usize,
    pub items: Vec<CompletionItem>,
}

pub struct SignatureHelp {
    pub name: String,
    pub args: Vec<String>,
    pub active: usize,
}

pub trait CodeLanguage {
    fn highlight(&self, text: &str) -> Vec<Vec<StyledSpan>>;
    fn indent_for(&self, doc: &str, line: u32) -> Option<u32> { None }
    fn fold_range(&self, doc: &str, line: u32) -> Option<(u32, u32)> { None }
    fn comment_tokens(&self) -> CommentTokens { CommentTokens::c_style() }

    fn completions(&self, ctx: &CompletionContext<'_>) -> Option<CompletionResult> { None }
    fn signature(&self, ctx: &SignatureContext<'_>) -> Option<SignatureHelp> { None }
    fn outline(&self, doc: &str) -> Vec<OutlineItem> { Vec::new() }
    fn snippets(&self) -> &[Snippet] { &[] }
}

pub struct CodeEditorState { /* ... */ }

impl CodeEditorState {
    pub fn new() -> Self;
    pub fn with_text(text: impl Into<String>) -> Self;
    pub fn text(&self) -> &str;
    pub fn set_text(&mut self, text: impl Into<String>, reset_undo: bool);
    pub fn cursor(&self) -> LineCol;
    pub fn selection(&self) -> Option<(usize, usize)>;

    pub fn insert(&mut self, text: &str);
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str);
    pub fn undo(&mut self) -> bool;
    pub fn redo(&mut self) -> bool;
    pub fn copy_selection(&self) -> Option<String>;
    pub fn cut_selection(&mut self) -> Option<String>;
    pub fn paste(&mut self, text: &str);

    pub fn handle_key(&mut self, key: KeyEvent, ticks: u64, lang: &dyn CodeLanguage)
        -> EditorOutcome;
    pub fn handle_mouse(&mut self, area: Rect, event: MouseEvent, lang: &dyn CodeLanguage)
        -> EditorOutcome;
    pub fn render(
        &mut self,
        view: &mut View<'_>,
        rect: Rect,
        lang: &dyn CodeLanguage,
        style: &CodeEditorStyle,
        ticks: u64,
    ) -> EditorMetrics;

    pub fn reveal(&mut self, line: u32, col: u32);
    pub fn set_breakpoints(&mut self, lines: &[u32]);
    pub fn set_debug_line(&mut self, line: Option<u32>);
    pub fn set_diagnostics(&mut self, diagnostics: Vec<Diagnostic>);
    pub fn set_issue_line(&mut self, line: Option<u32>);

    pub fn toggle_fold(&mut self, line: u32);
    pub fn open_search(&mut self);
    pub fn close_search(&mut self);
    pub fn search_next(&mut self);
    pub fn search_prev(&mut self);
    pub fn replace_current(&mut self);
    pub fn replace_all(&mut self);

    /// 光标在屏幕上的矩形，供应用绘制自定义签名提示/浮层
    pub fn cursor_rect(&self, rect: Rect) -> Rect;
    pub fn has_popup(&self) -> bool; // 搜索/补全/签名弹层是否打开
    pub fn drain_events(&mut self) -> Vec<EditorEvent>;
}
```

`EditorEvent` 建议包含：

```rust
pub enum EditorEvent {
    Changed,
    CursorMoved,
    SaveRequested,
    BreakpointToggled(u32),
    CompletionAccepted,
    SearchChanged,
    FoldChanged,
}
```

这样 roxy-can 在 `App::update` 中根据事件发送 `check_script` / `apply_script` / `set_breakpoints` / 保存命令，与现有 `ScriptsModal` 回调语义一致。

## 功能映射与分期

| CodeMirror / roxy-can 能力 | canvat 方案 | 优先级 |
|---|---|---|
| 多行编辑、选区、复制/粘贴、IME、Unicode/CJK | 复用/扩展 `TextInputState`，抽出 `CodeEditorState` | P0 |
| 行号、当前行高亮、鼠标点击/拖拽、视口滚动、`reveal` | `CodeEditorState::render` + `handle_mouse` + `EditorMetrics` | P0 |
| 撤销/重做、保存点 | 编辑事务 + undo/redo 栈 | P0 |
| 4 空格缩进、自动缩进/反缩进、自动配对、注释切换、移动/复制行 | 通用编辑器操作 + 语言缩进/注释 hook | P0/P1 |
| 语法高亮（`.rxcan`） | `CodeLanguage::highlight` + 行级缓存 + `CodeEditorStyle` 语法色 | P0 |
| 断点 gutter / 调试行 / 问题行 | 编辑器内置标记 + 事件 + `set_*` API | P0 |
| 搜索/替换（`Ctrl+F`/`Ctrl+H`、匹配高亮） | 内置搜索状态与顶部查找栏；先字面量，正则可选 | P1 |
| 折叠 gutter / `{` 块折叠 | `CodeLanguage::fold_range` + 折叠状态与占位符 | P1 |
| 补全弹窗（上下文、过滤、键盘选择、`Alt+/`、`Tab` 接受） | `CodeLanguage::completions` + 内置 popup；应用可注入候选 | P1（roxy-can 核心） |
| 函数签名提示 | `CodeLanguage::signature` + `cursor_rect` 浮层 | P1（roxy-can 核心） |
| 诊断/测试跳转、issue banner | `Diagnostic` + `set_diagnostics` + `reveal` | P0/P1 |
| Outline / 静态收发事实 / 快速插入 | `CodeLanguage::outline` + `Snippet` / `insert_text`；侧栏由 roxy-can 用 canvat 控件组合 | P1（可选） |
| 多光标 | `EditorState` 多选区/多光标扩展 | P2 |
| 软换行、正则搜索、迷你地图、LSP | 可选增强，不在首期 | P2/P3 |

## 渲染与性能建议

- **网格适配**：行号 gutter 固定列宽，代码区按 `ScrollAreaState`/自管偏移横向滚动；行号右对齐；光标用反转/块状样式；选择/当前行/诊断行用 `Style`/背景填充；折叠占位符占 1 格（如 `…` 或 `{…}`）。
- **语法高亮**：按行缓存 `Vec<StyledSpan>`，文档变更只失效受影响行（或先整体重算，脚本规模很小）；只在渲染可见行时取 spans。不要把语言逻辑写进 canvat 核心。
- **坐标**：内部用字符索引做编辑事务，对外提供 1-based `LineCol`；诊断列与 roxy-can `ScriptError` 对齐为 Unicode scalar 列，渲染时按 `char_width`/tab stop 换算显示列。注意 roxy-can 当前 lexer 把 `\t` 计为 1 列，而编辑器按 4 空格显示，建议适配器统一这个换算。
- **大文件**：首期按行 `Vec<String>` 足够（脚本通常几百到几千行）；如果未来需要编辑超大文本，再提供可选 `rope` feature，不污染核心依赖。
- **事件优先级**：`Esc` 先关闭搜索/补全/签名弹层，再退出全屏，最后由应用关闭 ScriptsModal；`Tab` 有补全时接受补全，否则缩进；`Ctrl+S` 返回 `SaveRequested` 由应用决定 Save/Apply。
- **鼠标捕获**：复用窗口后端的鼠标捕获；编辑器提供 `is_dragging()`，拖拽选区可超出矩形继续滚动。
- **主题**：`CodeEditorStyle` 应支持深/浅两套完整 token；未来可在 `Theme` 增加 `editor` 预设。

## roxy-can 迁移对接建议

1. **语言适配器**：在 roxy-can 中实现 `CodeLanguage`，优先复用 Rust 侧 `src/script/lexer.rs` / `parser.rs` / `compiler.rs` 和 catalog 数据；把 `scriptCompletions.ts` 的上下文规则迁到 Rust 适配器，避免维护 TS 与 Rust 两套语言规则。
2. **诊断**：将 `ScriptError { line, col, msg }` 直接映射为 `Diagnostic`；`ScriptCheckSummary.lines` 作为问题列表，点击调用 `editor.reveal(line, col)`。
3. **调试**：断点数组（1-based 行）传给 `set_breakpoints`；`DebugView.line` 传给 `set_debug_line` 并 `reveal`；F9/点击 gutter 产生 `BreakpointToggled` 事件，由 roxy-can 调用现有 `sendDebug({ action: "set_breakpoints" })`。
4. **补全与签名**：实现 `completions` / `signature`，复用 `ScriptFunctionHelp`、`Catalog`、`DerivedDef`、`SysVar`；`signature` 的坐标用 `cursor_rect` 定位，或由 roxy-can 用 `LayerStack` 绘制自定义浮层。
5. **ScriptsModal**：列表、工具栏、调试面板、测试/日志、文件对话框继续由 roxy-can 用 canvat 现有控件（`SplitState`、`ListState`、`ButtonState`、`LayerStack`、`OpenFileDialog`/`SaveFileDialog`）实现；canvat 只提供编辑器区域与事件。
6. **模板/快速插入**：`Template` 按钮调用 `editor.set_text` 或 `replace_range`；Outline/函数/报文快速插入调用 `insert` / `replace_selection`，不需要特殊编辑器逻辑。

## 给 roxy-can 的待确认问题

1. 首期必须保留的 CodeMirror 功能清单：搜索/替换、折叠、多光标、软换行、正则搜索、迷你地图，哪些是必需、哪些可以后置？
2. `.rxcan` 典型/最大行数与单文件大小，是否有超大脚本编辑需求？
3. 诊断列坐标希望采用哪种口径：Unicode scalar 列（当前 Rust lexer 行为）还是显示格列？tab 宽度是否固定 4？
4. 补全/签名/outline 逻辑放在 roxy-can 的 Rust 语言适配器，还是 canvat 提供一部分通用语言数据接口？
5. ScriptsModal 是否保持现有布局（左侧脚本列表 + 编辑器 + 下方检查/调试/测试/日志），还是迁移时重做？
6. 是否需要在 canvat 中支持 `.rxcan` 之外的第二种语言（如派生表达式、配置、其他脚本）？如果只有 `.rxcan`，canvat 保持通用 trait + `SimpleLanguage` 即可。
7. 主题配色是否直接复用当前 Web dark/light token（注释/字符串/数字/关键字/函数/变量/运算符/括号等），还是有新的原生主题方案？

## roxy-can 建议 / 反馈（2026-12-21）

迁移顺序先做 Standard 主面板（Trace / Messages / Rate / Graphic / Values / State /
Statistics / Bus load / Spec / SOME/IP / Write），Scripts 编辑器排在 Panel 页之后；
canvat 编辑器按下面口径推进即可，roxy-can 侧实现 `CodeLanguage` 适配器。

1. **首期必须保留**：多行编辑、CJK/IME、选区/复制剪切粘贴、撤销重做、4 空格缩进与
   括号后自动缩进、自动配对、注释切换、行移动/复制、行号/当前行、语法高亮、
   搜索/替换（`Ctrl+F`、查找下一个/上一个、替换当前/全部）、诊断行与 `reveal`、
   断点 gutter / 调试行、补全弹窗（`Tab`/`Enter` 接受、`Alt+/` 打开）与函数签名提示。
   折叠放 P1；多光标放 P2（当前 `.rxcan` 使用很少）；软换行、正则搜索、迷你地图不做首期
   必须项，迷你地图可以不做。
2. **脚本规模**：典型 100–800 行，最大预计几千行、远小于 200 KB；首期按行 `Vec<String>`
   足够，不需要 rope。
3. **坐标口径**：`ScriptError.col` 当前是 1-based Unicode scalar 列（`\t` 在词法器中
   计 1 列）。诊断/选区/补全统一用同一 1-based scalar 列，渲染时再由 canvat 按显示格
   换算（tab 固定 4 空格显示，CJK 宽 2 格）；不要要求 roxy-can 改词法器列号。
4. **语言逻辑归属**：补全、签名、outline、语法高亮全部放 roxy-can 的 Rust 适配器；
   canvat 只提供 `CodeLanguage` / `CompletionProvider` 等 trait、轻量 `SimpleLanguage`
   与弹窗/签名浮层渲染。不要硬编码 `.rxcan`、DBC 或 catalog。
5. **ScriptsModal 布局**：保持现有三栏形状——左侧脚本列表、中间编辑器（含行号/断点）、
   下方检查/调试/测试/日志；先不重做布局，后续再评估折叠侧栏。
6. **语言范围**：当前只有 `.rxcan`；派生表达式编辑器以后可复用同一 `SimpleLanguage`
   或 `TextInputState`，不需要第二种完整语言支持。
7. **主题**：直接映射当前 Web dark/light 的注释/字符串/数字/关键字/函数/变量/运算符/
   括号 token 到 `CodeEditorStyle`，跟随应用 `Theme` 切换；不另造一套配色。

另：`View::big_text` 的缓存淘汰建议见 canvat 仓库的 `ROXY_CAN_UI_REQUIREMENTS.md`。
