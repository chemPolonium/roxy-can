# roxy-can

基于 Rust 的 CAN / FlexRay / Ethernet 总线分析工具，使用 `canvat` 原生窗口（Direct2D/DirectWrite），不依赖浏览器。窗口使用 canvat 集成无边框模式（保留 Windows 原生边框、圆角与阴影，最大化时方角）：不额外占用行，第 0 行同时是菜单栏与窗口标题栏——左侧是 Project / Layout / Setup / View / Help 菜单，右侧在窗口三键前只显示项目名与未保存 `*` 标记，最右 9 格由 canvat 覆盖最小化 / 最大化-还原 / 关闭矢量按钮（正常态保留顶栏底色并融入菜单栏，悬停/按下有反馈，关闭悬停为红色）；菜单标题仍可悬停点击，其后的空白顶栏区域可拖动移动窗口、拖到屏幕顶部最大化或左右边缘贴靠、双击切换最大化/还原，四边/四角按整格缩放。多总线、每条总线加载 DBC 或 ARXML/FIBEX 描述，覆盖经典 CAN、CAN FD、错误帧与远程帧，支持 Kvaser / Vector 硬件连接、与 Vector 工具链兼容的 ASC / BLF 录制与回放、经典 PCAP / PCAPNG 以太网抓包回放与 PCAP 录制，以及类 CAPL 的仿真节点脚本。Windows x64 可执行文件见 [Releases](https://github.com/chemPolonium/roxy-can/releases)。

![赞美洛琪希](Roxy.jpg)

赞美洛琪希

![Sample workspace: Calibration and Graphic | Trace, Messages and Values](screenshot.png)

![Analysis layout: Rate and Bus load | State and Messages stats](screenshot-layouts.png)

![Maximized Graphic with A/B analysis](screenshot-signals.png)

![Calibration connected to the scripted Body ECU with Trace](screenshot-calibration.png)

![Car lights Panel operation page](screenshot-panel.png)

![Panel edit mode with the Right light Value selected](screenshot-panel-edit.png)

![Node Scripts editor with the sample Body ECU source](screenshot-scripts.png)

![Interactive Generator with EngineStatus signal sources](screenshot-generator.png)

截图来自原生 canvat 窗口，使用默认 Roxy 主题：首图是 sample 默认工作区（左栏 Calibration / Graphic，
右栏 Trace / Messages / Values，显示已连接的脚本 ECU 与闪烁中的车灯）；随后依次是分析布局
（Rate / Bus load | State / Messages stats）、最大化 Graphic（实线 A/B 游标与两列区间读数统计）、
Calibration 与 Trace 并排（已连接状态与读写确认）、Panel 操作页（车灯按钮 / Lamp / Value）、
Panel 编辑模式（属性栏）、Node Scripts 编辑器（示例 Body ECU 脚本）和 Interactive Generator
（Generator 条目与展开的信号源）。界面风格窄边距、直角、无装饰阴影，支持
Roxy / Orange / Dark 三套主题。Roxy 默认主题灵感来自 `Roxy.jpg` 角色的低饱和冷蓝配色：
Mist `#F4F6FB` 页面底、White `#FFFFFF` 卡片/输入/弹窗、`#E9EDF6` / `#EDF0F7` / `#DDE3F0` 冷中性表面、
`#C9D2E5` 柔和长春花蓝选中行、`#1B2233` / `#121826` 墨蓝正文、`#4E586C` 可读次级/禁用文字、
`#B9C3D6` / `#D8DEEA` 边框；深去饱和海军蓝 `#1E2840` 主按钮配浅色文字，长春花蓝 `#5D6BA8`
（hover `#4E5C93` / focus `#56649E` / tint `#DCE2F3`）仅做小面积强调，语义色用 muted `#557D6E` /
`#9A6A45` / `#A84E55` / `#5878A8`，保持克制、可读性优先的层次而不是高饱和“科技蓝”。
Orange 是原浅色主题，采用实测 Claude/Anthropic 配色：
Ivory `#FAF9F5` 页面底、White `#FFFFFF` 卡片/输入/弹窗、Cream `#F5F4ED` / Parchment `#F0EEE6` / Oat `#E8E6DC`
中性表面、Ink `#141413` 正文与主按钮（配 Ivory 文字）、`#5E5D59` 次级文字、`#D1CFC5` / `#DEDCD1` 边框；
Clay `#D97757` 仅小面积强调（hover `#C6613F` / focus `#C46849`），语义色用 muted Olive `#788C5D`、
Sky `#6A9BCC`、Error `#BF4D43`；Dark 保持深蓝高对比。三套主题的禁用控件都保持可读对比度。
主题色板统一来自 `canvat::Theme` 的 `ThemePalette`：按钮、面板、表格、输入框、弹窗、Scripts 代码编辑器与图表/状态色共用同一套语义 token。roxy-can 在 `theme.rs` 中采用“固定少量色槽 → 主题映射 → 语义角色”
三层：所有槽位标题栏保留克制的主题 `header` 表面底色，左侧面板名与紧随其后的 `▾` 组成页眉菜单，其后紧跟 Expand / Collapse / Clear 等页眉操作按钮；菜单与操作按钮都使用普通文本样式（平时常规字重、不加粗、不使用特殊/悬停背景，鼠标悬停时加粗并使用 `strong` 文字，禁用项灰显不可点），不再用高饱和角色色整块填充；面板类型角色色仅保留给总线/状态/数据等有语义的内容强调，弹窗标题仍以高对比易读为优先。总线按 CAN / FlexRay / Ethernet 着色，
状态栏、工具条、收发方向与 Buses 详情使用语义角色；主操作使用深色 `primary` + 浅色文字的 `primary_style`，普通/次要按钮使用中性 `secondary` 底色 + 正文 `secondary_style`，强调色只做小面积强调；所有滚动条轨道为当前主题页面背景、滑块为原轨道基色按 0.40 半透明呈现并带主题边框；控件只请求角色，不直接写颜色。
截图由被忽略的测试 `generate_readme_screenshots` 离屏渲染生成，更新界面后可运行
`cargo test generate_readme_screenshots -- --ignored` 重新生成。

完整操作语义见 [docs/usage.md](docs/usage.md)，产品定位与体验准则见 [docs/product.md](docs/product.md)，脚本语言见 [docs/script_language.md](docs/script_language.md)。

## 功能

默认且唯一的界面是 **canvat 原生 Standard 工作台**：顶栏 Project / Layout / Setup / View / Help 菜单（Project
把新建 / 打开 / 保存放在最前，View 含工作区与主题，Help 含帮助页与 About 版本信息）；下一行左侧是高频的
Start/Pause/Resume 合并符号键（▶ / ⏸ / ▶，随状态切换）、独立 Stop 键（■）、`● REC`（始终显示，录制中红色强调）、Mode 工具条
（符号键保留颜色区分、不显示文字），右侧紧接 Frames / 帧率（不显示 Frame rate 标签）/ Trace ring / Sim time /
Bus mode 实时统计（数值固定宽度右对齐：Frames 9 格、帧率 8 格、Trace ring 9 格、Sim time 8 格，后接 `f/s` / `s` 单位）；无效操作按钮统一灰显且不接收点击：停止时 Stop、Replay 模式 Record、空面板的 Expand/Collapse/Clear、无信号的 Graphic PNG/+Cur/Fit/Hold/Stack、空回放队列的 `▶`/`▶ to…`，空列表的空状态同时给出下一步提示（窄窗口自动省略放不下的项）；回放模式下第三行放
Replay 控件（倍速只显示倍率/Fast，`▶ 1 s` 是分体按钮：点主体按当前时长播放，点右侧 `▾` 或右键
按钮打开时长预设菜单；`▶ to…` 打开输入目标时间的确认弹窗；Replay setup 只在 Setup 菜单里），
进度轨嵌在该行右侧剩余宽度里，不再单独占一行。Standard 工作区支持 **Single column / Double column** 两种列模式（顶栏 Layout 菜单切换），每列是纵向槽位栈：每个槽位右上角有 1×1 方块 `█`（左键拖动调整上槽高度/顶部槽位向下或下槽向上越界时交换顺序/跨列按落点 y 插入，右键菜单 Add empty panel above / Add empty panel below / Close；关闭一栏最后一个槽位保留一个 Empty 槽位，只剩一个 Empty 时 Close 禁用）；空面板页眉可直接点击选择已有面板，Empty 不在候选列表里。状态/信息行位于工具条/回放条下方、工作区上方，双栏时其专用 1×1 方块调整左右栏宽（单栏隐藏），槽位方块不改变栏宽；没有自由 dock 或浮动窗口。槽位页眉左侧面板名后紧跟 **▾** 菜单（平时不加粗、无特殊背景，鼠标悬停时加粗），其后依次排列该面板的页眉操作按钮（Expand / Collapse / Clear 等，同样平时不加粗、无特殊背景、悬停加粗，禁用时灰显）；点击 **▾** 直接列出已有面板供切换（若面板已在其他槽位则交换），不提供新建入口（新建面板在 Measurement Setup）。原生辅助快捷键：`Ctrl+N` 新建工程、`Ctrl+O` 打开工程、
`Ctrl+S` 保存、`Ctrl+Shift+S` 另存、`Ctrl+T` 在 Roxy / Orange / Dark 主题间循环切换（随窗口状态持久化，下次启动恢复）、`F5` 启动/停止、`F9` 暂停/恢复整个仿真、`F1` 帮助、
`Tab` 在表格间切换焦点、`Ctrl+C` 复制选中行；所有文本输入框（面板搜索、弹窗表单、Panel 属性栏等）支持左键点击定位光标、拖动选区、双击选词，选中后可用 `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+A` 复制、剪切、粘贴或全选。界面内不在按钮、菜单、状态栏、底部提示或弹窗里重复显示
快捷键提示，完整快捷键表统一放在 **Help** 页（`F1`）里；弹窗表单统一标签列宽、正文/底部提示分隔线、底部错误/提示行裁剪方式，主操作与危险操作靠右；所有弹出窗口都可用键盘 Esc 或右上/底部的
**Esc** 按钮关闭。勾选项统一使用 canvat `CheckboxState`（原生窗口/离屏为 2×1 格矢量直角方框与对勾；Filter 启用、Trigger 启用与 Ext/Edge up、Replay generators、Scripts Enabled、Generator On/FD/BRS 及 Filter NOT 共用），宿主只保留点击命中与命令映射；原生窗口默认字体链为 `Sarasa Fixed SC` → `SimHei` → `Consolas`（没有 SimHei 的外文系统回退到 Consolas），默认字号跟随 canvat 为 14 logical px（96 DPI 下按 DPI 缩放），缺符号交给 DirectWrite 系统 fallback。选择型控件统一用下拉菜单（选中项带 `●`），不再点击轮换选项；槽位页眉菜单等下拉按钮交互统一由 canvat `DropdownButton` 处理（完整触发区松开保持打开，长菜单被窗口边缘夹取后即使压在光标下，普通点击松开也不会误选菜单项，菜单打开后重叠区域内仍可正常悬停、点击或滚轮选择；按下后显式拖离触发区，拖走再拖回任意可见菜单项（含与触发区重叠处）松开仍会选中，仅在触发区内抖动不选中、拖离后在弹窗外松开取消），不再在 roxy-can 手搓触发区矩形。
原生窗口由独立 `bus-core` 线程推进核心：GUI 只发送 `BusCommand`、读取不可变 `Snapshot`，周期文字读数仍按 10 Hz 节流以避免高速数字闪烁，键鼠操作即时响应；命令结果、状态行和 Fast 回放帧通过 canvat `RepaintHandle` 唤醒窗口重绘（核心线程不直接触碰 GUI）。Fast 回放在核心线程连续推进，每约 16 ms 发布快照并唤醒界面（目标约 60 FPS），期间进度条持续刷新、Stop/Pause 可即时响应；手动 drive 只保留给确定性测试和无头 CLI。
顶栏菜单打开后，鼠标悬停到其他标题会直接切换下拉菜单；`Left`/`Right` 也可切换，`Esc` 或再次
点击当前标题关闭（使用 canvat `MenuBarState`）。所有下拉菜单（顶栏、工具条、槽位页眉、弹窗选择器与
右键菜单）支持原生按下-拖动-释放选择：在启用项按下并拖到目标项后松开即选中，拖出菜单或菜单外松开
取消；直接点击触发按钮后松开仍保持菜单打开，由 canvat `MenuState::handle_mouse` 统一处理。任一菜单打开时在菜单外右键会直接关闭当前菜单并把这次右键交给新位置（可立刻弹出新目标的上下文菜单），在菜单内右键保持忽略。打开顶栏
或工具条下拉菜单时不会先预亮第一项，移出菜单栏或下拉菜单后悬停高亮会清除，不会残留。
Start/Pause/Resume 与 Stop 符号按钮、Mode、回放速度/时长、面板页眉
（Max/Restore、Hold/Live、时间窗、Overlay/Stacked、Expand/Collapse）等会切换文案/符号的按钮按最长候选
预留固定宽度并按左右各 1 格内边距居中，点击时按钮和相邻按钮位置不跳动；下拉菜单的选中/悬停项绘制连续整行背景，
分组使用独立强调色的 `MenuItem::section` 标题与分隔线（Project 的 Recent projects、Setup 的
Bus & replay / Measurement / Automation 等）；Mode、回放倍速、播放时长都是各自范围独立的下拉菜单。
整场测量控制只在工具条（以及 F5 / F9），顶栏不重复 Run 菜单；面板 Clear 只在各面板页眉，Setup 不再
重复 Clear 项；状态条不再重复 Record，顶栏项目名旁也不再重复 Mode。

- **观测主面板**：Trace / Messages / Rate / Graphic / Values / State / Messages stats /
  Bus load / Spec / SOME/IP / Write 都可放进任意槽位；Write 长行按面板宽度自动折行（时间戳只在首行显示，续行缩进对齐消息正文）、支持按类别/文本/`0x…` 过滤、
  行右键复制/导出 CSV 与点击 `0x` 地址跳转 Trace 查询；Recorder 作为特殊 Measurement 面板也可从
  Measurement Setup 放入槽位（显示状态、文件、过滤、计数与 Start/Stop、Connect/Disconnect）。
  Trace 页眉只有 Clear；Messages / Trace 的 Data 列默认宽 25 格，完整显示 8 字节十六进制载荷并留出余量；Messages 的 CAN 行在 Data 列用主题强调色加粗标出相对上一帧变化的字节（首帧、相同载荷与 RTR 不标）；Messages 页眉
  Expand / Collapse / Clear，Expand 与 Collapse 作用于全部已解码信号行；展开的信号子行用 `TableState::row_span_rect` 跨整行显示名称/值/raw/label，数值按声明 min/max 与 factor 精度固定宽度，同一消息的展开行再按弹性制表符对齐 `=`、值、单位、raw 与 label 列。暂停是整场仿真暂停（工具条
  符号暂停/恢复或 F9）：发生器/脚本/触发器不再发送，Trace/录制/统计不再接收新帧。Trace / Messages / Graphic / Values /
  State 支持多实例；Values / State 的 `+ Add` 打开可搜索信号选择器（支持 `bus:` / `msg:` / `ecu:` / `sig:` / `unit:` 组合筛选，输入字段前缀时弹出补全列表，可用上下键或鼠标选中，Enter/Tab 采用，鼠标滚轮只滚动候选窗口并保持选中项不变，弹层复用 canvat `CompletionPopupState`）。Graphic 的 `+ Add` 打开两栏传输式信号选择器：左栏 **Available** 列出尚未加入的信号，右栏 **Selected** 按显示顺序列出已加入信号；两栏上方各有独立筛选框（当前激活框显示主题高亮闪烁光标，未激活框由 canvat `TextInputState` 自动显示灰色静态光标），中间 `->` / `<-` / `>>` / `<<` 四个按钮（单行按钮移动当前选中行，`>>` / `<<` 移动对应栏当前筛选结果的全部行），双击列表行可直接移到另一栏；右栏右侧 `↑` / `↓` 调整选中行顺序，也可直接拖动右栏行重排。右栏成员恒为已选中的读数信号（一定显示在图例与底部读数表），每行只保留 **Plot** 勾选框控制是否画曲线（取消 Plot 后仍留在右栏只读数、用 `◇` 标记；移回左栏才移除）；右栏表头 Plot 勾选框只对当前右栏筛选结果全选/取消 Plot。图例右键的 **Mode** 也只切换 Plot；Plot 状态与顺序随工程保存。行 / 图例 / 曲线右键菜单随面板变化。
  Graphic 支持多游标（`+ Cur` / 右键 `Add cursor here` 新增、拖动游标移动）、加粗曲线与高区分度 8 色 series 调色板、平移/滚轮缩放/Fit/Live/Hold（拖动平移保持 HOLD，不自动回 Live）、约 1.5 倍率加密的时间窗档位（100 ms–30 days，滚轮/Fit/恢复都吸附到档位；Graphic 页眉不再提供时间窗下拉菜单，当前时间窗与 LIVE/HOLD 状态显示在搜索行 Filter 右侧）、Overlay/Stacked 独立 Y 轴与
  智能整刻度自动量程、Y 模式（Auto/Lock/Fit all/DBC）、触发 marker、Reference 日志/CSV
  叠加与 offset 编辑、搜索过滤、右栏每信号只保留 Plot 勾选框（右栏成员恒为 Read，在图例与底部读数表显示数值；Plot 可取消）、
  最大化 A/B 读数统计（底部表格在宽画幅自动分两列）与区间 CSV 导出、游标/视图/Y Lock 持久化与 PNG 导出；时间轴始终保持当前时间窗档位的完整跨度，数据
  总时长不足或 Live 回放刚开始时左边界停在 0、曲线从左向右延伸且右侧保留空白，满窗后才随
  播放头向左平移（回放精确查询只解码到当前播放头，不提前显示未播放帧）；Graphic 曲线只走
  精确路径，搜索行状态区分
  加载中显示 `loading`，正常完成不额外显示徽标，缺数据/失败才显示 `exact/partial` / `exact unavailable` / `exact failed`（不再有 sampled
  回退曲线）：LIVE 回放的当前窗口在订阅的全帧率 recent ring 覆盖时直接同步读取 ring，保持
  完整的精确数据，不逐帧发起/取消日志查询（大文件回放不再闪烁）；HOLD/平移/缩放或 ring 未覆盖时，在后台
  用原始日志稀疏时间索引按当前可见窗口精确解码（只处理当前可见信号，旧查询自动取消，窗口结果受
  LRU 限制；ASC/BLF/PCAP/PCAPNG 都按稀疏块索引接近目标时间），拖动/缩放后的加载期间保留该面板上一次精确曲线（按新窗口裁剪显示，
  不显示 sampled 数据），新结果到达后替换，避免空白闪烁；精确窗口内每个 1000 Hz / 0.1 ms 采样都参与绘制、游标读数和 A/B 统计，
  绘制只在显示预算不足时按时间桶保留真实最小/最大值；派生通道按依赖源在精确窗口内重算（纯表达式/
  窗口函数从所需前缀起步，累计积分/低通按稀疏 checkpoint 缓存状态快照复用），未录制实时输入与
  脚本 `emit_value`/系统变量流直接使用订阅的全帧率精确历史（共享内存预算裁剪最旧样本），实时派生
  也从源精确历史重算；历史被裁剪或窗口未被覆盖时对应曲线留空并标 `[no exact data]`，状态标
  `exact/partial` 或 `exact unavailable`，绝不把采样历史当精确数据画；A/B 区间 CSV 按真实采样
  时间戳输出精确事件行（日志回放与实时精确历史都支持；派生列重算，运行时合成流由全帧率历史提供，
  历史未覆盖该区间则导出报错，不再整表回退 sampled 对齐网格）；回放日志不整份解码常驻内存；
  右键绘图区可把 A/B 区间原始帧切片为 ASC/BLF/PCAP（复用同一稀疏索引与流式读取）；Stacked 每 lane 高度为字符整数倍且最小 2 字符，左侧图例按 lane 顶端对齐并用两行显示信号名称与实时值，Overlay 图例放不下时末尾显示 `… +N more`，
  lane 过多时可纵向滚动（图例/轴区滚轮或 Shift+滚轮，右侧矢量滚动条）；仅悬停游标线时显示水平双向
  箭头，其他位置保持默认箭头（绘图区仍可拖动平移）；Y 轴刻度只在右侧显示，不画横向刻度网格线，Stacked lane
  之间保留一条实线分隔（竖向保留时间刻度实线）；曲线与时间网格铺满绘图区宽度，右侧仅保留 Y 轴标签列；Values 紧凑三行卡片（首行独立表头底色 + 标签 + raw/min/max/单位或 Bar，下面两行大数字；数值按行设置的小数位固定显示，整数也补足小数位）用 `canvat::View::big_text`；
  Trace / Messages / Graphic / Values / State / Messages stats / SOME/IP 支持每实例快速搜索，
  其中 Trace / Messages / Graphic / Values / State / Messages stats 共享 AND/OR/NOT 高级
  filter 树与可保存的命名筛选库（随工程 workspace 持久化）；表格用 canvat `TableState`
  （虚拟滚动、列宽拖拽、三态排序、canvat 交替行条纹与默认开启的表头边界规则层竖线，数据区默认不画竖线；竖线不占字符格；悬停/拖动列宽边界（左右各半格命中）显示水平调整光标）。Values 的 Range/Bands 进度条、
  Panel Bar、回放进度轨与 Analyze 读取进度均用 canvat 0.14.0 `BarStyle` 像素矢量条；
  列表与表格滚动条统一走 canvat 矢量 `ScrollbarStyle`（`ThemePalette::scrollbar_style()`）：轨道为当前主题页面背景、滑块为原轨道基色按 0.40 半透明呈现、外圈加主题边框；主面板表格/自绘列表、弹窗列表和选择器统一为滚轮一格滚动 3 行。
- **Calibration（CCP 标定）**：单例面板，由用户在槽位页眉菜单手动选择，不自动占用槽位、不出现在 Measurement Setup 的新面板列表。面板页眉依次提供 Connect/Disconnect、Read all、Restore all、+ Add、Edit、Delete、Load A2L… 等操作；正文顶部连接栏选择 CAN 总线并填写 CRO / DTO CAN id 与 station address，Connect/Disconnect 需在测量运行且未暂停时使用，收到 ECU 肯定应答（CRM 返回码 0）后显示 `Connected · CCP x.y · <ECU id>`；左侧为 VALUE 参数列表（`+ Add` / `Edit` / `Delete`，定义 Name、Address、类型 U8/I8/U16/I16/U32/I32/F32/F64、字节序、factor/offset、单位、min/max、只读/可写），`Load A2L…` 可导入 A2L 中标量 VALUE CHARACTERISTIC 的地址、类型/字节序、线性转换 factor/offset、单位、限值与只读标记（支持 IDENTICAL、线性 RAT_FUNC/LINEAR 与标量 DIRECT `FNC_VALUES`；CURVE/MAP、非线性转换、BIT_OPERATION/BIT_MASK 等跳过并在控件附近汇总原因；需已断开且未打开定义表单，成功后替换 VALUE 定义并清空旧 baseline/当前值）；右侧显示地址/访问属性/基线/错误与带可见边框的 Raw、Physical 输入框，提供 Read、Write raw、Write phys、Restore：首次读取保存 baseline，写操作后自动读回校验，还原把选中或全部可写参数写回 baseline 并再次读回确认，操作完成后提示行显示肯定应答结果（如 `Wrote … · readback verified`），任何失败原因留在字段或面板控件附近。核心经 `BusCommand` / `Snapshot` 运行 CCP 2.1 master（CONNECT、GET_CCP_VERSION、EXCHANGE_ID、SET_MTA、UPLOAD、SHORT_UP 及被拒时回退 SET_MTA+UPLOAD、DNLOAD、DISCONNECT，超时/重试随总线时钟推进），复用现有 CAN 硬件与虚拟总线并走同一条接收/绘制路径；VALUE 定义、连接配置、baseline 与当前值随工程保存。
- **Buses 完整窗口**（`Buses`）：列表/工具栏/详情动作/节点/费率下拉/确认全部支持鼠标点击与滚轮；
  选择总线后通过下拉菜单编辑 CAN Bitrate / FD data phase（值显示为带 `▾` 的按钮，菜单紧贴按钮下方）、
  CAN/FR 改名、添加/移除 DBC/ARXML/FIBEX 描述（`+ Add description…` 为按钮，文件选择器支持多选，可一次绑定多个文件；ARXML 多 cluster 依次选择并继续处理余下文件）、
  切换 CAN 节点模拟（`sim` / `off` 为带矢量细边框的状态徽标，节点行文字整体可点击）、通过下拉菜单选择 CAN/FlexRay/Ethernet 硬件通道或 live port（与 Bitrate / FD data phase 共用同一款 canvat `DropdownButton` 风格按钮与下拉菜单，菜单锚定在按钮下方）、Detach、
  `FRAME-LENGTH` 开关、Bus mode Local only / Real bus、刷新硬件；硬件探测结果收进下拉菜单而非
  平铺列表；移除总线前确认，错误内联显示。
- **Interactive Generator**（`Setup → Generator`）：TUI 式分组列表 + 紧凑条目表格 + 选中项
  Inspector。左侧按 CAN / FlexRay 总线与 Replay blocks 分组；右侧表格列对齐显示 On / ID / Name /
  Cycle / FD / BRS / Src，点击行选中条目（PgUp/PgDn 切换），在下方详情区编辑周期、Hex、
  FD/BRS、信号激励源（Ramp / Sine / Step / Random / Triangle / Counter 通过下拉菜单选择）与静态物理值；
  可搜索的 Add message / Add source 列表；CAN 与 FlexRay 条目都可展开 Sources 编辑激励源或 Static
  values 写入物理值（FlexRay 按槽位描述编码），纯 CAN ARXML 也进入生成器目录并支持静态物理值编码；
  按描述声明的发送槽添加 FlexRay 条目；Replay blocks
  表格与详情区可新增、复制、编辑、启停、移除（名称、总线、节点过滤、hex id 过滤、ASC/BLF 日志），
  校验与加载失败就地显示。
- **Measurement Setup**（`Setup → Measurement setup`）：单一树形管理器 + Inspector（树结构与拖拽落点走 canvat `TreeState`），不再按 Recorder 与其他观测面板分标签页。左侧从 `Simulation / Replay` 数据源根节点展开，直接子项是没有 Input filter 的面板/Recorder，或顶层 Filter；Filter 下再挂子 Filter 与分配给它的面板/Recorder（树线连接、缩进显示，含隐藏实例、当前布局槽位与断开状态）；右侧编辑选中项。Recorder 是特殊的 Measurement 面板类型，与 Trace / Messages 等共用树节点、Slot 下拉与 Standard 工作区槽位：槽位里的 Recorder 面板显示状态、文件、Input filter、Written / Filtered / Errors、最近写入错误、Start/Stop 与 Connect/Disconnect；每个 Recorder 独立运行，至少保留一个。
  工具条 `+ Filter` / `+ Child` 新建顶层或子 Filter，`+ Trace / + Messages / + Graphic / +
  Values / + State / + Recorder` 新建额外面板/Recorder 实例（默认隐藏，可在 Inspector 的 Slot 下拉中加入当前布局）。
  整行/整窗格宽度都是落点区域，空白按最近行吸附，拖到上下边缘会自动滚动；拖拽时顶部显示当前
  拖动项/目标/动作横幅，所有可落点带 `nest / assign / direct / top` 标记，悬停目标加粗外框与
  高亮，非法落点用错误色外框并给出原因；Filter 可拖到另一个 Filter 上嵌套，
  面板或 Recorder 拖到 Filter 上分配输入过滤，拖到 `Simulation / Replay` 根节点可解除 Filter
  或把子 Filter 提到顶层；右键行有切换启用/连接、改名、删除等动作。Filter Inspector 提供 Name / Text / Parent 下拉 / 启用切换 / `+ Child Filter` /
  Delete；Panel Inspector 提供实例改名、Filter 下拉、Slot 下拉、Disconnect/Connect 与 Delete
  （每类至少保留一个实例，删除后槽位自动落到剩余实例）；Recorder Inspector 提供 Name / File / Ids/FR/ETH、Filter 下拉、Slot 下拉、Start/Stop、Connect/Disconnect 与 Delete，并显示当前录制的 Written / Filtered / Errors 与最近写入错误。Filter 文本是 CAN id / 通道 / FR slot / Ethernet flow
  列表（如 `100, CAN1:3F4x, FR0:13, ETH0:0800:vlan=100`）；Ethernet token 为 `ETH<总线>:<EtherType 或 *>`，
  可追加 `:vlan=<id|none>`、`:src=<12 位十六进制>`、`:dst=<12 位十六进制>`、`:len=<载荷字节数>` 精确匹配
  整条 flow，未写的字段不限制；RecordFilter 分别维护 CAN/FR/Ethernet 白名单，只写 CAN/FR 时 Ethernet
  sidecar 仍记录全部流量，写 ETH token 后按 flow 过滤且被拒帧不会创建空 sidecar。嵌套链上每一级
  非空文本按 AND 叠加、单级内按 OR，任一级被禁用都会断开该分支下的面板与 Recorder；删除父 Filter
  会把子 Filter 提升到父级并迁移直接分配。所有 Filter、嵌套关系、分配与断开状态随工程保存（旧扁平
  工程自动按顶层/启用兼容加载）。
  Trace 标题在环形缓冲/FR 历史发生丢弃时追加 `N dropped`。Measurement Setup 根节点与底栏显示观测计划校验摘要（错误/警告
  与首条原因），Start 前会把全部问题写入 Write 窗口，不阻塞启动。
- **Replay setup**（`Setup → Replay setup`）：管理回放源与
  录制——`Add file…`（文件选择器支持多选，一次加入多个录制）/ `Add folder…`（系统文件夹选择器）/ `Refresh`、已保存来源逐个移除、Analyze（后台读取进度条，
  完成后显示时长/帧数/CAN·FR·ETH 通道数）、编号的 Sources（文件夹/文件来源）、**Recording files**
  （File / Source 编号 / Modified / Size，来自上面来源的录制文件，长列表带滚动条；单击当前行高亮
  用于 Analyze/Channel map 预览，双击直接加入 Playback queue，不直接决定播放）、**Playback queue**
  （`+ File` / `+ All` / `Clear`，逐项 `↑` / `↓` / `×` 排序删除；Start 只播放这个有序队列，
  队列为空时拒绝启动并提示添加录制，每项显示当前播放指针，随工程保存）、
  Run generators during replay（测量中禁用，日志已有的 ID 静音）与 Channel map（按录制通道逐行用下拉菜单选择
  As-is / 工程总线 / No replay，立即生效并随工程保存）。
- **Variables**（`Setup → Variables`）：TUI 标签页 + 表格 + 紧凑多行 Inspector；System Variables
  增删改、校验、实时值编辑与 BandSet 下拉绑定；Band sets 带表头的区段编辑（边界与按名称/颜色显示的颜色下拉菜单）；Values 卡片右键 Settings… 可绑定 BandSet 与小数位；
  Computed channels 表达式编辑、引用插入、Recompute 与删除。
- **Triggers**（`Setup → Triggers`）：独立工具栏 + 对齐规则表格 + Inspector 表单；条件类型下拉
  添加、全部条件/动作/限制编辑（条件、动作、Recorder、Transport 下拉选择）、复制、删除、启用/停用、
  单条与全局 Re-arm、录制 limits（冷却/最大次数/pre/post），以及 `.rxtriggers` JSON 导出/导入与校验。
- **Scripts**（`Setup → Scripts`）：管理节点脚本（新建/重命名/Enabled/绑定节点），
  Check / Apply / Revert / Template / Load / Save / Save As / Remove 与确认，断点（F9）与
  Debug（arm/continue/step/over/out/pause/stop/restart）、测试结果、检查摘要、节点日志与帮助。
  断言失败保留首次失败行号/时间与 expected/actual/容差详情，Tests 面板点击跳转，Write 输出明细；
  无头 `--test --test-json` 输出同口径 JSON 报告（CI 冒烟工程 `examples/ci-tests/`），并可用
  `--project <p> --replay <log> --fast --test` 对固定日志做全速回放回归。
  编辑器使用 canvat 0.14.0 的 `CodeEditorState` 与 roxy-can `.rxcan` 语言适配器（高亮、补全（按光标位置分上下文：`on` 后只补事件关键字，`on message` 后只补当前通道 DBC 报文名，`on can/extended` 后补 `message`，`on fr` 后补 `slot`；表达式内才补函数/局部变量/关键字；单字符只按前缀匹配，多字符做前缀/子串/按序子序列模糊排序；鼠标滚轮只滚动补全候选窗口并保持选中项不变）、
  签名提示、outline 与诊断；`CodeEditorStyle::from_theme` 从当前 `ThemePalette` 派生背景/语法/选区/弹层颜色，随 Roxy / Orange / Dark 主题切换；`on message X {}` 光标停在 `{}` 中间按 Enter 由 `.rxcan` 语言钩子展开为多行缩进块），不另造编辑器本体；支持多光标（`Ctrl+D` 下一个相同词/选区、
  `Ctrl+Alt+Up/Down` 上下加光标、`Alt+Click` 切换光标）、软换行（`Wrap` 按钮切换，默认开启）、
  正则搜索/替换（`Ctrl+F` / `Ctrl+H` 打开搜索栏，`Alt+R` 或搜索栏 `.*` 切换正则，支持捕获组
  `$1` 展开并就地显示非法正则原因）；调试支持 Step Into / Step Over / Step Out。
- **Panel 槽位视图**：Standard workspace 的槽位页眉菜单额外列出每个已有 Panel 页（`Panel · 页名`），每个槽位独立选择页面并随工程保存页索引；槽位内以内容区左上角为原点 1:1 只读展示该页（不缩放、不滚动、超出槽位直接裁剪），不显示编辑页签/Inspector/选择框，但保留 Operate 交互（Button / Toggle / Setpoint；Setpoint 输入由该槽位拥有的页面上下文提交）。没有编辑 Panel 槽位的入口，编辑仍只在 Panel page 进行。
- **Panel 页面**（`View → Workspace → Panel page` 进入，同一组单选项切回 Standard workspace）：
  仍保留第 0 行菜单、播放工具条/统计与回放条，Panel 自己的顶栏从工具条下方开始；
  固定字符网格画布，默认 80×24 字符格，坐标和控件尺寸全部以字符格为准（例如 W=5、H=1
  即 5 字符宽、1 字符高）；多页面 book。顶栏左侧是页面 Tab 栏（当前页高亮，`+ Page` 新建页），
  右键页面 Tab 提供 Duplicate / Rename / Delete；右侧保留 Edit / Export… / Import…。Edit 下第二行
  只有 Undo / Redo / `+ Add ▾`（选择 Button / Value / Bar / Lamp / Toggle / Setpoint 直接创建控件；
  `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` / `Ctrl+C` / `Ctrl+V` 快捷键与最多 64 步撤销/重做保留），
  控件的右键菜单提供 Copy / Paste / Duplicate / Delete。画布上拖动移动、拖右下角 `█` 手柄缩放
  （按字符格吸附）；Edit 模式右侧 inspector 常驻：选中控件时编辑属性，未选中控件时显示
  Page inspector，可直接编辑 Name / Width / Height（画幅 20–400 × 5–300 字符格，缩小不能把现有
  控件裁到画幅外），点击画布空白取消选中。控件有
  Button（On click 下拉二选一：Send message / Script action；Send message 支持 CAN / FlexRay /
  Ethernet / SOME/IP 的 bus、目标地址、hex 数据；已知 CAN/FlexRay 帧可切 Encoding=Physical
  并按 `Signal=value; ...` 写物理值由统一模型编码）、Value（只读信号/派生/SysVar、小数位与
  Band set 绑定；多信号有序 `sources` 按高度纵向排布，每个信号占 2 行：标签 + 值/单位）、
  Bar（多信号有序 `sources`，每个信号占 2 行：标签+值+单位 / min-max 填充条，Level set 多级颜色）、
  Lamp（源值达到阈值点亮，颜色槽位可编辑；绑定 Level set 时按区段颜色多级点亮）、Toggle（写
  SysVar 0/1）与 Setpoint（写 SysVar 或 Signal 下拉选择，并携带参数触发同名脚本动作）；Value / Bar
  的 Sources 使用与 Graphic 相同的两栏传输式多选选择器（左栏 Available / 右栏 Selected，双筛选、
  四个移动按钮、双击移动、右栏上下按钮与拖动排序，按右栏顺序保存 `sources` 数组并把第一个同步到
  旧 `source` 字段，选中全部订阅）；Lamp/Setpoint 的 Source 与 Toggle/Setpoint 的 Sysvar 沿用可搜索单选选择器（含 clear，
  支持 `bus:` / `msg:` / `ecu:` / `sig:` / `unit:` 组合筛选与弹出式候选补全，可用上下键或鼠标
  选择并按 Enter/Tab 采用，滚轮只滚动候选窗口而不改变选中项），选中自动订阅，不再手输引用文本。页面以
  `roxy-can.panel-page` v1 存进工程；Export… / Import… `.rxpanel` 严格校验格式、版本、画幅、
  控件类型与最小尺寸、越界、未知动作、物理值字段以及重叠，导入失败不改动现有页面。
- **动态总线**：数量不固定，在 Buses 窗口增删、改名，每条总线单独加载 DBC 或 ARXML/FIBEX
  描述；删除总线时观测器、过滤器与生成器条目自动重映射。
- **DBC / ARXML 解码**：复用报文只解当前那一组；值表显示枚举文本；浮点信号按位模式解码并带
  类型标记；DBC 注释、`VFrameFormat`、`SIG_VALTYPE_`、`SG_MUL_VAL_` 与周期属性进目录。
- **帧模型**：经典 CAN、CAN FD（变长载荷至 64 字节、BRS / ESI）、错误帧、远程帧；Trace 在
  ID 列标 `FD` / `FD·B` 徽标。
- **总线负载与规格**：按总线给出加权负载与帧率、12 s 曲线、错误帧计数；Spec 对照数据库声明
  判定 Unknown / Dlc / Cycle / Missing，支持 Clear；Spec 槽位页眉 **Rules** 在面板内展开 Tolerance %
  与 Grace cycles 内联编辑条（Apply / Cancel，随工程保存）。
- **FlexRay**：可同时监听多路，每路独立 FIBEX / AUTOSAR ARXML 集群描述（FIBEX 文件使用 `.xml` 后缀，按根元素识别，Buses 详情列出描述声明的 ECU 及其发送帧）；同一槽按周期相位或 A/B 通道承载的多帧及同名信号按帧分别订阅和保存；帧与信号按该路描述
  解码，与 CAN 帧在 Trace 按时间混排；生成器、脚本、触发器与 Panel 可发送，硬件 TX 已接，
  单口回环仍待第二节点验证。
- **车载以太网 / SOME/IP**：加载 AUTOSAR Ethernet 矩阵或 FIBEX，Npcap 实时口收发，离线
  PCAP/PCAPNG 与 BLF 以太网回放，ASC/BLF/PCAP 录制；SOME/IP over UDP/TCP（含 SD）解码到
  SOME/IP 页；信号可进入 Graphic / Values / State，`FRAME-LENGTH 含 L2 头` 随工程保存。
- **统一 ARXML 导入**：一次读取文件内 CAN / FlexRay / Ethernet cluster 并分别建路。
- **触发器**：信号越阈、ID 出现、错误帧、周期超时、FlexRay 帧/信号/超时、系统变量越阈、
  CAN 载荷字节、E2E、以太网 flow 与 SOME/IP 条件；动作含录制启停、发 CAN/FR/ETH/SOME/IP
  报文、插入标记、清空 Trace、写系统变量与脚本动作。
- **仿真节点脚本**：类 CAPL 语言，支持事件、定时器、信号/系统变量/派生通道读写、波形与数学
  内建、`expect_*` 断言、文本文件读写（`file_exists` / `file_read` / `file_write` /
  `file_append`）与按区间原始日志切片（`slice_log`，可循环批量落盘）、每回调指令预算与出错自动停止；源码保存在独立 `.rxcan` 文件，工程
  只记录相对路径。语言参考见 [docs/script_language.md](docs/script_language.md)。
- **派生信号**：表达式引用 `[Bus:Frame:Signal]` / `[derived:Name]`，支持算术、比较、数学函数、
  窗口函数、累计积分与一阶低通；有名称、单位与 Bands，随工程保存。
- **系统变量**：命名空间变量（初值 / 界限 / BandSet / 单位 / 备注），脚本读写，发布为可观测
  流，每次测量开始复位初值。
- **录制与回放**：读写 Vector ASC / BLF（含 FlexRay 与 Ethernet 对象），PCAP/PCAPNG 回放；
  多 Recorder 独立运行且可放入 Standard 工作区槽位作为 Recorder 面板；命名 Input filter 可分配到 Recorder 与观测面板；Replay setup 管理源、
  Analyze、生成器注入、回放队列与 Channel map；回放条提供倍速菜单（只显示倍率/Fast，含 Fast）、
  `▶ <时长>` 分体按钮（主体播放，右侧 `▾` 或右键打开时长预设菜单；100/500 ms 显示为 `.1s` / `.5s`）、
  `▶ to…` 目标时间确认弹窗，以及嵌在该行右侧带触发标记的总时长矢量进度轨（点击前方播放到目标，点击后方只移动
  图表视图；停止时 Play for / to 自动开始 Replay；Replay 行用固定槽位（Queue、时间/状态、速度与播放按钮）保住进度轨，队列出现/消失和时间位数变化不改变进度轨长度或按钮位置）；`--convert` 支持纯流式转码。
- **工程文件（.rxproj）**：总线与描述文件、硬件挂载、Recorder 与命名 Filter、观测窗口及其实例、
  信号选择、生成器、触发器、系统变量、BandSet、派生通道、Replay 源/队列与通道映射、Panel 页与布局存一个
  JSON；DBC/ARXML/FIBEX 路径相对工程目录，整个文件夹可移动。未保存改动在新建工程、打开工程或退出前
  询问 Save / Discard / Cancel。Project 菜单保留最近 8 个工程（机器本地
  `%LOCALAPPDATA%\roxy-can\recent-projects.json`），可一键重开或清除。
- **命令行**：无头仿真、回放、脚本检查、日志转码、信号 CSV 导出与硬件探测见下方。

剩余能力缺口、低优先暂缓项与界面增强见 [TODO.md](TODO.md)。

## 构建与运行

需要 Rust 工具链（edition 2024）。不需要 Node.js 或前端构建。

```sh
cargo run                                         # 默认：canvat 原生 Standard 工作台
cargo run -- --native --project <path.rxproj>     # 打开工程（停止状态）
cargo run -- --native --replay <path.asc|blf|pcap|pcapng> # 载入并开始回放
```

运行测试：

```sh
cargo test
```

`cargo build --release` 产出的 exe 可单独拷走运行：默认直接打开原生窗口，窗口位置/大小与 Roxy / Orange / Dark 主题选择
一起写入同一个 `%LOCALAPPDATA%\roxy-can\window.state`（`x/y/cols/rows/maximized` 与 `theme=roxy|orange|dark`；旧 `light` 值按已改名的 Orange 读取；
环境变量缺失时回退系统临时目录，不依赖编译机源码路径）。窗口图标作为 PE 资源嵌入 exe，不依赖源码目录或外部 `.ico`；
目标系统是 Windows 10 / 11 x64：Direct2D / DirectWrite 等系统 DLL 由系统自带，MSVC CRT 静态链接。
Kvaser / Vector / Npcap 驱动 DLL 只在使用对应实时硬件时需要，缺失时在对应硬件页面报错，不影响程序启动。
Buses 打开时的硬件探测在后台线程中启动隔离子进程（每个探测超时 5 s），不会阻塞窗口事件；Buses 立即
使用上次缓存结果打开并显示 `Probing…`，探测完成后自动刷新列表。第三方驱动崩溃、挂起或超时只会变成
Buses 里的 `hardware: ...` 内联错误，不会带崩主窗口。

## 上手

1. 菜单 **Project → New project**（Ctrl+N）新建空白工程（无总线、无 DBC，使用默认观测面板与布局），
   或 **Open project…**（Ctrl+O）打开已有工程，或 **Sample project** 自己选择目标文件夹，
   在其中的 `roxy-can-sample/` 下生成示例（`databases/sample.dbc`、3 条发生器信号与
   Trace / Messages / Graphic / Values / Calibration 默认工作区，以及 `scripts/body_ecu.rxcan`
   车灯 ECU 脚本和名为 `Car lights` 的 Panel 页）；在 **Buses**
   里加总线、加载 DBC 或 ARXML/FIBEX。
2. 工具条 **Mode** 选择 Simulation / Replay 后点 **▶ Start**；回放统一在
   **Setup → Replay setup** 把录制加入 Playback queue（单项就是单文件回放），再点 ▶。
3. **Buses** 里把 DBC 节点切到 **Simulated**，用 **Bus mode** 选 Local only 或 Real bus；
   在 **Setup → Generator** 里逐条打开发送的报文、调数值与激励。
4. 要录制时在 **Setup → Measurement setup** 选中 Recorder（或把 Recorder 放进工作区槽位）设置文件与 Input filter，用 Start / Stop 单独控制；按 **Ctrl+S** 保存工程。
5. **Spec** 页看实测流量与数据库声明的对账结果；**Variables / Triggers / Scripts** 在 **Setup**
   菜单打开；**Panel** 页在 **View** 菜单切换。

样例演示车灯控制与 CCP 标定：点 **▶ Start**，在 **View → Workspace → Panel page** 打开
`Car lights`，点 **Toggle lights** 按钮发送 `LightSwitch`（0x501），`Body ECU` 脚本收到后发送
`LightStatus`（0x502）驱动 **Left light**（Lamp）和 **Right light**（Value）闪烁；切回
**Standard workspace** 的 **Calibration** 面板，`Connect` 后 `Read all` 可读到预置的
`FlashInterval`（地址 `0x2000`，U16 LE，单位 ms，默认 500，范围 50–2000），用 `Write phys`
改小/改大间隔即可实时改变脚本的闪烁节奏，`Restore` 还原默认值。该示例用脚本模拟 CCP 2.1
从站，属于标定读写演示，不是 UDS 诊断；脚本内存每次 Start 重新初始化为 500 ms。

## 命令行

脱离界面也能跑，适合放进 CI：

```sh
roxy-can --check-script <node.rxcan>            # 编译脚本，打印静态收发集与响应映射
roxy-can --project <p.rxproj> --duration 10 --stats out.csv   # 无头仿真整个工程
roxy-can --project <p.rxproj> --replay <in.asc> --fast --test --test-json report.json
                                                # 固定日志全速回放 + 工程脚本断言回归
roxy-can --project <p.rxproj> --profile bench   # 用档案覆盖角色和整套硬件挂载
roxy-can --convert <in.blf> <out.asc>           # 日志转码，保留 FlexRay 行
roxy-can --export-csv <in.blf> --dbc <a.dbc> --out signals.csv  # 按信号定义把日志导成 CSV
roxy-can --kvaser-probe                         # 列出 Kvaser 驱动可见的通道
roxy-can --vector-probe                         # 列出 Vector 通道；有 FlexRay 口时以只收方式试开
roxy-can --vector-tx-probe 2                    # 打印该通道实际收到的驱动事件，用于核对发送结果
```

非零退出即失败。

## 文档

- [产品定位与体验准则](docs/product.md)：能力边界与改界面的取舍
- [使用说明](docs/usage.md)：每个窗口的操作语义与统计口径
- [节点脚本语言参考](docs/script_language.md)：完整的语言手册
- [架构文档](docs/architecture.md)：核心/原生宿主边界、模块分工与开发约定
- [TODO.md](TODO.md)：还没做的事

## 主要依赖

- [canvat](https://github.com/chemPolonium/canvat)：原生窗口、字符网格/矢量/大字绘制、控件与代码编辑器核心
- [can-dbc](https://github.com/marcelbuesing/can-dbc)：DBC 解析
- [memmap2](https://github.com/Razaek/memmap2-rs)：ASC/BLF 大文件流式读取
- [flate2](https://github.com/emoryns/rust-flate2)（rust_backend）：BLF zlib 容器解压

## 许可

GPL-3.0，详见 [LICENSE](LICENSE)。测试语料与第三方声明见
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
