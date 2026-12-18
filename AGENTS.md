# 给 agent 的守则

## 产品与体验准则

先读 [`docs/product.md`](docs/product.md)。硬规则：

- CANoe 是能力上限，不做诊断/TSN/通用 HMI；目标是免费的监测与简单自动化，不是功能数量。
- **不新增顶层入口或按钮，除非同时删掉一个旧入口或省掉一步**；同一任务只保留一条明显路径。
- 默认简单、进阶折叠；新规则默认关闭，空配置不发送。
- 禁用要说明原因，错误留在控件附近，不能只靠 toast。
- 表格优先减列、加行详情，不靠横向滚动堆列。
- 改功能必须同改 README/usage/TODO，并删除过时说法。

## UI 只有 Web 一套

前端在 `web/`（Preact 10 + TypeScript + Vite），后端是 `src/web.rs` 的 axum
宿主；Rust 核心（`bus` / `app` / `observe`）不依赖任何 UI 库。不要在 Rust 里
再加桌面窗口或第二套界面。

- 固定外壳：Standard 工作区提供 **Focus / Split / Main + side / Quad** 四种固定布局
  （顶栏 ▦ Layout 菜单切换）；每个槽位一个面板，用页眉菜单选择或移动到另一个槽位。
  Values / State / Trace / Messages / Graphic 可多实例；一个实例只在一个槽、
  不浮动，可在 **Layout → Pages…** 新建、隐藏或删除。顶栏 **Standard / Panel** 切换操作页。不要做自由 dock、
  任意嵌套分割或窗口管理器；布局切换与槽位分配都只是同一套固定外壳的预设。
- 界面风格：窄边距、直角（状态灯等小指示器除外）、无装饰阴影/渐变；新增样式
  复用 `web/src/minimal.css`，不要给组件再加圆角卡片。
- Panel 操作页是固定画布（默认 1280×720）、8px 网格，不做缩放或流式重排；
  控件坐标按格保存，拖动/缩放必须吸附网格。画幅尺寸也按格保存，缩小前
  必须保证所有控件仍在画布内。全屏用应用内固定层，不调用浏览器原生
  Fullscreen API，画布尺寸保持不变。控件类型有 Button（**On click** 二选一：
  Send message / Script action；未配置时为 no-op，仿真控制只在顶部工具栏）、
  Value（只读信号/派生/SysVar，可按升序上限分段染数字颜色）、
  Bar / Gauge（按 min/max 填充，复用同一套色段）、Lamp（源值达到阈值时点亮，
  颜色可选）、Toggle（写 SysVar 0/1）与 Setpoint（写 SysVar 或 DBC 信号，
  按所属后端的量程夹取，可带脚本动作）。
- 新控件先进入 `panelPage.ts` 的控件注册表（创建/字段/最小尺寸/补丁），
  调色板（Edit 里的 **+ Add** 菜单）与属性栏由注册表生成，不要在 PagePanel
  里加类型分支；绑定解析与可用性判断放 `panelBinding.ts` 的纯选择器，并补
  单测。Edit 下属性栏常驻，未选中控件时显示 Panel/画幅属性，避免选区切换
  导致画布横移。Panel 是多页面 book：页面名、画幅与控件按页保存。
- 页面文件 `.rxpanel` 只在前端序列化（format + version + page，无控件 id），
  Export 用 Blob 下载，Import 用 `FilePick` 在浏览器读文本并作为新页面追加。
  导入必须严格校验：未知类型、越界、低于最小尺寸、重叠都报错且不改动现有
  页面，不要静默丢弃或夹取。
- Source/SysVar 这类带建议的输入用自绘 suggestion 下拉（fixed 锚定到输入框），
  不要用原生 `<datalist>`：浏览器弹层的字号/主题不受页面 CSS 控制。
- 大表手写固定行高虚拟化（`TraceTable.tsx`）；曲线用 canvas 手写抽稀，
  不要引入表格/图表组件库。
- 浏览器文件交换走 `/api/upload`、`/api/download` 与 per-user 数据目录；
  不要给页面加任意主机路径读取接口。

## 界面语言

- 窗口标题、标签页、按钮、表头、状态/错误行、输入提示等**主界面文案一律英文**；
  代码注释继续用中文。
- 悬停/弹窗注释以英文为主；遇到不容易一眼看懂的领域规则，可以在末尾加一行
  `中文：…` 的简短解释。不要把中文留在按钮、表头这类需要快速扫读的位置。
- 格式化占位符、单位与已有快捷键不要顺手改。

## 前端状态与命令：快照只读，写入集中

新面板和新控件按 `SignalPicker` / `BusesModal` 的形状写：

- 弹窗/面板自己的草稿、选中、搜索框放在组件本地 state；跨会话的工程状态
  放 `App` 或 core 快照，不要塞进前端全局单例。
- 后端数据只读：组件通过 props 拿 `state`/`catalog`，不要直接改写；
- 用户动作只产出 `Command`（定义在 `web/src/types.ts`），由 `app.tsx` 的
  `run()` POST 到 `/api/command`；默认值、合法性、总线写入都留在 Rust；
- 新增命令必须同时在 `WebCommand`、TypeScript `Command` 和 UI 调用点落地，
  并至少补一条 Rust 无头测试走真实 core；
- 表格/曲线更新要保持增量协议（`epoch/seq`、`signalsEpoch/since`），不要
  每次轮询重发全量。

## 验证

改 UI 要跑 `npm run build`、`cargo fmt --check`、`cargo clippy --all-targets`、
`cargo test --all-targets`，并在 1280×800 与 1024×768 下检查主要标签页和
弹窗没有横向溢出。验证用的服务、浏览器必须停掉，不要留后台进程。

## 编译与发版

- **给用户回复前必须先编译 release 版本**：跑 `npm run build` 和 `cargo build --release`（需要时一并跑完整验证和冒烟测试），不需要事先确认。
- **没有用户明确确认，不要发布 release**：改版本号、提交 Release、建 tag、推 tag、创建 GitHub Release 都要先得到用户明确同意。确认前可以准备发布说明、版本号和验证结果，但不执行发布动作。

## 提交与推送

- 提交时机由 agent 自行决定；每次修改并通过验证后，可以自行决定是否提交、推送。
  提交信息按仓库现有风格写清变更范围，不要留 WIP 或半成品提交。

## 工具

- 命令优先使用 PowerShell 7+（`pwsh`），不要用 Windows 自带的 PowerShell 5.1
  （`powershell.exe`）：两者在语法和编码上的差异会让同一脚本得到不同结果。
