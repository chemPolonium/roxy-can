# 给 agent 的守则

## 产品与体验准则

项目仍处于 alpha 阶段，没有外部用户；**破坏兼容的更新是完全允许的**。不要为了兼容旧工程字段、旧 CLI 参数/输出或旧数据结构保留冗余分支、兼容层或迁移代码，优先选择统一、简洁、正确的当前设计；文档同步删除过时说法即可。

先读 [`docs/product.md`](docs/product.md)。硬规则：

- CANoe 是能力上限，不做诊断/TSN/通用 HMI；目标是免费的监测与简单自动化，不是功能数量。
- **不新增顶层入口或按钮，除非同时删掉一个旧入口或省掉一步**；同一任务只保留一条明显路径。
- 默认简单、进阶折叠；新规则默认关闭，空配置不发送。
- 禁用要说明原因，错误留在控件附近，不能只靠 toast。
- 表格优先减列、加行详情，不靠横向滚动堆列。
- 改功能必须同改 `README.md`、`docs/usage.md`、`TODO.md`（涉及架构/脚本时同步
  `docs/architecture.md` / `docs/script_language.md`），并删除过时说法，不保留“历史遗留”段落。

## UI 只有 canvat 原生一套

界面全部在 `src/native/`，基于独立的 `canvat` crate（当前固定 git rev 见
`Cargo.toml`，Direct2D/DirectWrite 原生窗口）。Rust 核心（`bus` / `app` / `observe` /
`config` / `project` 等）不依赖任何 UI 库，不读写窗口状态；不要在 Rust 里加第二套界面、
浏览器壳、Web 宿主或 Node 前端。遇到 canvat 的问题时不要在本仓库里做 workaround，也不要
复制一份框架代码：先按标题搜索标题为 `canvat` 的 sessionID：
`opencode api session.list --param "search=canvat"`；找到后通过 opencode API
`tools.opencode.session.prompt` 向该 canvat session 发消息复用它，没有找到再通过 opencode
接口新建一个指向 canvat 仓库、标题含 `canvat` 的 session，让它按 canvat 自身的 `AGENTS.md`
流程完成修改、验证和提交；然后回到本仓库升级 `Cargo.toml` 中的 canvat 依赖 rev 并同步文档。

- 固定外壳：Standard 工作区支持 **Single column / Double column** 两种列模式（顶栏 Layout
  菜单切换），每列是纵向槽位栈，最多两列；每个槽位有稳定 id、面板内容（`None` 即内部
  Empty 槽位，不出现在候选列表）和高度权重。每个槽位右上角有 1×1 方块：左键拖动调整
  槽位高度/顺序或跨列按落点 y 插入，右键菜单 `Add empty panel above` /
  `Add empty panel below` / `Close`；关闭一栏最后一个槽位后保留一个 Empty 槽位，只剩一个
  Empty 时 Close 禁用。状态/信息行位于工具条/回放条下方、工作区上方，双栏时其专用 1×1
  方块调整栏宽（单栏隐藏）；槽位方块不控制栏宽。Trace / Messages / Graphic / Values / State
  可多实例；一个实例只在一个槽、不浮动，可在 Setup → Measurement setup 新建或隐藏。
  顶栏 Standard / Panel 切换操作页。不要做自由 dock、任意嵌套分割或窗口管理器。
- 界面风格：窄边距、直角（状态灯等小指示器除外）、无装饰阴影/渐变；颜色统一走
  `src/native/theme.rs` 的“固定色槽 `ColorSlot` → light/dark `ThemePalette` → 语义角色
  `Role`”三层，控件只请求角色，不直接写 RGB/hex。新增样式复用 canvat `Theme` 与
  `theme.rs` 的 `st` / `role_style` / `render_button` 等辅助。
- 顶栏只保留 Project / Run / Layout / Setup / View / Help；工具条第 1 行是 Start/Stop、
  Pause/Resume、Record、Mode 与实时统计，回放时第 2 行放回放控件与内嵌进度轨。界面内不在
  按钮、菜单、状态栏、底部提示或弹窗里重复显示快捷键提示；完整快捷键表只在 Help（F1）。
  会切换文案的按钮用 `theme::max_label_width` 预留固定宽度，点击时自身和相邻按钮不跳动。
  所有弹窗用 Esc 键或可点击的 Esc 按钮关闭；选择型控件用下拉菜单，不点击轮换选项。
- Panel 操作页是固定字符网格画布（默认 80×24 字符格，不是像素网格），不做缩放或流式
  重排；控件 X/Y/W/H 直接按字符格保存，拖动/缩放按字符格取整并夹在画幅内。画幅超出可用
  区域时按字符裁剪。全屏用应用内固定层，不调用浏览器/系统 Fullscreen API，画布尺寸保持
  不变。控件类型有 Button（On click 二选一：Send message / Script action；未配置时为
  no-op，仿真控制只在顶部工具栏）、Value（只读信号/派生/SysVar，可按升序上限分段染数字
  颜色）、Bar（按 min/max 填充，复用同一套色段）、Lamp（源值达到阈值时点亮，颜色可选）、
  Toggle（写 SysVar 0/1）与 Setpoint（写 SysVar 或信号，按所属后端量程夹取，可带脚本
  动作）。
- Panel 是多页面 book：页面名、画幅与控件按页保存。新控件先进入 `src/native/panel.rs`
  的控件注册/字段/最小尺寸/校验路径，调色板与属性栏由同一套数据生成，不要在绘制处按类型
  复制分支；绑定解析与可用性判断放纯选择器并补单测。Edit 下属性栏常驻，未选中控件时显示
  Panel/画幅属性，避免选区切换导致画布横移。`.rxpanel` 导入必须严格校验：未知类型、越界、
  低于最小尺寸、重叠、非法动作都报错且不改动现有页面，不静默丢弃或夹取。
- 大表用 canvat `TableState` 虚拟滚动（固定行高），曲线用 canvas/`View::vector` 手写
  抽稀，不引入表格/图表组件库。展开信号子行用 `TableState::row_span_rect` 跨列显示，并按
  消息组用弹性制表符对齐 `=`、值、单位、raw 与 label。自绘列表/弹窗统一走 canvat
  `ScrollState` 等原语，滚轮步长与表格一致。
- 弹窗草稿、选区、搜索框放 `Ui` 或各子模块（`scripts.rs` / `variables.rs` / `triggers.rs` /
  `measurement.rs` / `replay.rs` / `panel.rs`）的本地状态；跨会话工程状态放 `App` 或
  `config.rs` 的工程结构（UI 不透明状态放 `project_workspace` 的命名段）。

## 界面语言

- 窗口标题、标签页、按钮、表头、状态/错误行、输入提示等**主界面文案一律英文**；
  代码注释继续用中文。
- 悬停/弹窗注释以英文为主；遇到不容易一眼看懂的领域规则，可以在末尾加一行
  `中文：…` 的简短解释。不要把中文留在按钮、表头这类需要快速扫读的位置。
- 格式化占位符、单位与已有快捷键不要顺手改。

## 状态与命令：快照只读，写入集中

- 后端数据只读：UI 只读 `App.snap`（或通过 `App`/`native::model` 的纯投影），不直接改核心状态。
- 用户动作统一产出命令：核心写入经 `BusCommand` 到 `BusCore`（`src/bus/`），默认值、夹取、
  合法性、总线/文件写入都留在核心；宿主只收集输入并派发命令。
- 新增命令必须同时在 `bus.rs` 的 `BusCommand`、`src/bus/core_command.rs` 的处理、宿主调用点
  落地，并至少补一条走真实 core 的无头测试（`headless_tests.rs` / `app_tests` / `bus::tests`）。
- 快照更新保持增量/共享结构（分块 `Arc` 历史与 trace 环、`epoch/seq` 类计数），不要每帧
  复制全量历史。UI 只把 `App::update()` 的结果画出来；跨帧缓存放 `Ui`，不修改快照。
- 新增/修改面板数据流时同步 `src/native/model.rs` 的纯投影与 `src/native/filter.rs` 的字段
  定义；筛选/搜索逻辑与绘制分离并补单测。

## 验证

改代码要跑：

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

改原生界面还要跑离屏 `Buffer` 渲染测试（`cargo test` 已覆盖主要面板/弹窗），并在
1280×800 与 1024×768 下检查主要标签页和弹窗没有横向溢出；验收用的服务/进程必须停掉，
不要留后台进程。测试计时断言只做同机对照，缺测试数据的用例必须失败，不许跳过。

## 编译与发版

- **给用户回复前必须先编译 release 版本**：跑 `cargo build --release`（需要时一并跑完整
  验证和冒烟测试），不需要事先确认。
- **没有用户明确确认，不要发布 release**：改版本号、提交 Release、建 tag、推 tag、创建
  GitHub Release 都要先得到用户明确同意。确认前可以准备发布说明、版本号和验证结果，但不
  执行发布动作。

## 提交与推送

- 提交时机由 agent 自行决定；每次修改并通过验证后，可以自行决定是否提交、推送。
  提交信息按仓库现有风格写清变更范围，不要留 WIP 或半成品提交。

## 工具

- 命令优先使用 PowerShell 7+（`pwsh`），不要用 Windows 自带的 PowerShell 5.1
  （`powershell.exe`）：两者在语法和编码上的差异会让同一脚本得到不同结果。
