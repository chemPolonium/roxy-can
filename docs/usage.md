# 使用说明

界面是 **canvat 原生窗口**（Direct2D/DirectWrite，默认 14 logical px 字号并按 DPI 缩放）。窗口采用 canvat 集成无边框模式，保留 Windows 10/11 原生边框、圆角与阴影（最大化/全屏为方角，最大化时客户区贴齐工作区不裁切顶行），不额外占用行：
应用第 0 行同时是菜单栏和窗口标题栏，左侧是 Project / Layout / Setup / View / Help 菜单，右侧在窗口三键前只显示
项目名与未保存 `*` 标记；最右 9 格是最小化 / 最大化-还原 / 关闭三个按钮（按钮正常态保留顶栏底色，
悬停/按下有反馈，关闭悬停为红色）。菜单标题保持悬停/点击；菜单后的空白顶栏区域可拖动移动窗口、拖到屏幕顶部最大化或
左右边缘贴靠、双击切换最大化/还原；拖动窗口四边或四角按整格缩放。关闭仍会走未保存改动的
Save / Discard / Cancel 确认。
各面板能做什么、数字按什么口径算、出错时说什么，下面按窗口说明。总览与快速上手见 `README.md`，
脚本语法见 `docs/script_language.md`。

原生窗口快捷键：`Ctrl+N` 新建工程、`Ctrl+O` 打开工程、`Ctrl+S` 保存、`Ctrl+Shift+S` 另存、`Ctrl+T` 循环切换 Roxy / Orange / Dark
主题、`F5` 启动/停止、`F9` 暂停/恢复整个仿真、`F1` 帮助、`Tab` 在表格间切换焦点、`Ctrl+C` 复制选中行；文本输入框获得焦点时 `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+A` 分别复制、剪切、粘贴或全选输入内容。
界面按钮、菜单、状态栏、底部提示和弹窗内不重复显示快捷键提示，完整快捷键表（含 Scripts 编辑器）
统一放在 **Help** 弹窗（`F1` 或 **Help → Help**）里；**Help → About roxy-can** 打开 About 弹窗
（版本、定位与许可证）。顶栏菜单打开后
指针悬停到另一个标题会直接切换下拉，`Left`/`Right`
也能切换，`Esc` 或再次点击当前标题关闭；下拉打开时不会预亮第一项（鼠标移入或键盘选择后才高亮），所有菜单支持按住并拖动到启用项后松开选中（先拖走再拖回任意可见菜单项松开仍选中，拖出菜单或菜单外松开取消），仅点击触发按钮或仅在触发区内轻微抖动时松开后菜单保持打开；长菜单被窗口边缘夹取后即使弹窗压在光标下，普通点击松开也不会误选光标下的菜单项，只有显式拖离触发区并拖到菜单项再松开才选中；菜单保持打开后，重叠区域里的可见菜单项仍可正常悬停、显式点击或滚轮选择；任一菜单打开时在菜单外右键会直接关闭当前菜单并把该次右键交给新目标（右键另一行/图例/曲线可直接打开新的上下文菜单），菜单内右键不误触；选中/高亮项为连续整行底色，分组用强调色小标题
（如 Project 的 Recent projects、Setup 的 Bus & replay / Measurement / Automation）和分隔线区分。
Mode、回放倍速与播放时长是各自独立的工具条下拉。勾选项统一走 canvat `CheckboxState`：原生窗口与离屏渲染在共享 2×1 格槽位绘制矢量直角方框/对勾；命中区域和动作仍由宿主映射到对应命令。面板搜索框激活时按键归输入框；弹窗或菜单打开时全局快捷键暂停。
输入字段点击进入编辑（点击未激活字段时同时把光标落到点击列；已激活字段支持左键点击定位、拖动选区、双击选词，拖出输入框会安全夹取到行首/行尾/首末行，悬停显示 I-beam 光标），Enter 提交、Esc 取消；`Ctrl+A` 全选、`Ctrl+C` 复制选区、`Ctrl+X` 剪切选区、`Ctrl+V` 粘贴替换选区；点击其他控件会先提交当前字段。所有弹出窗口都可
用键盘 Esc 关闭，右上角或底部的可点击关闭按钮统一标为 **Esc**。未保存改动在新建工程、打开工程、
新建样例或退出前询问 **Save / Discard / Cancel**（无工程路径时 Save 先走另存为）。

## 工作区与布局

- **动态槽位布局**：顶栏 **Layout** 菜单只切换 **Single column** / **Double column**；每列是纵向槽位栈，最多两列，没有自由 dock 或浮动窗口。每个槽位右上角有 1×1 方块 `█`：左键拖动在非顶部槽位上调整上一槽与本槽高度（本槽反向补偿，其余槽位不变）；把下方槽位的小方块向上拖到上一槽顶部/页眉时两者交换顺序（上一槽挪到下面，不再把上一槽压到 0 而遮住；未松手拖回恢复原顺序），拖动顶部槽位越过下一槽后同样交换两者顺序（未松手拖回恢复原顺序）；拖到另一列时按落点 y 将目标槽位切成上下两段插入（目标槽位保留上半段、新槽位获得下半段；落点在目标槽位顶部边界/方块位置时插到其上方），目标槽位高度不足/被压到 0 时直接拒绝拖动、不崩溃。点击空白处右键该方块打开菜单：**Add empty panel above** / **Add empty panel below** / **Close**；关闭一栏最后一个槽位后保留一个 **Empty** 槽位，只剩一个 Empty 时 **Close** 禁用。没有最小槽位高度限制。状态/信息行位于工具条/回放条下方、工作区上方，双栏时在该行分栏位置提供专用 1×1 方块调整左右栏宽（单栏时隐藏/禁用），槽位方块不控制栏宽；分隔线只显示、不拦截鼠标。布局（列模式、各列槽位顺序/面板/高度、栏宽）随工程保存；旧固定布局数据忽略并回退默认双栏布局。
- **槽位面板**：面板菜单位于页眉左侧紧跟在面板名称后的 **▾**（平时常规字重、不加粗、不使用特殊/悬停背景，鼠标悬停时加粗），其后紧跟 Expand / Collapse / Clear 等页眉操作按钮（同样无特殊背景、平时不加粗、鼠标悬停时加粗；禁用项灰显且不接收点击）。点击 **▾** 打开槽位菜单，菜单直接列出全部已有面板实例（不显示 Empty、不提供新建入口），从中切换面板；若该面板已在其他槽位则交换两个槽位面板。Empty 槽位的页眉可直接点击选择真实面板。新建 Trace / Messages / Graphic / Values / State 实例统一在 **Setup → Measurement setup** 中进行。
  Trace / Messages / Graphic / Values / State 多实例；Recorder 是特殊的 Measurement 面板，可在
  Measurement Setup 的 Slot 下拉中放入槽位（也可在槽位菜单中直接选择已有 Recorder）；其余为单例。
- **面板页眉**：槽位标题栏统一使用克制的主题 `header` 表面底色；左侧面板名后紧跟 ▾ 菜单，其后紧跟各面板自己的运维按钮（Trace 的 Clear，Messages 的
  Expand / Collapse / Clear（Expand / Collapse 作用于全部信号行），Values 的 + Add / 1 col|2 col 下拉 / Clear，State 的 + Add /
  时间窗下拉 / Clear，Graphic 的 Overlay|Stacked 下拉 / + Add / + Cur / Fit / Hold|Live /
  PNG / Max|Restore，Spec 的 Rules / Clear）。所有选择型按钮点击后打开下拉菜单，不再点一次换一项。
  会切换文案的按钮（Start/Stop、Pause/Resume、Mode、回放倍速/播放时长/播放按钮、
  面板页眉按钮等）按最长候选文案固定宽度并左右各留 1 格内边距，点击时按钮自身和相邻按钮都不会移位。
- **按钮禁用态**：当前状态无作用的操作统一灰显且不接收点击，并在控件附近/空状态说明原因：停止时 Stop、Replay 模式 Record、空面板的 Expand / Collapse / Clear、无信号 Graphic 的 PNG / + Cur / Fit / Hold / Stack、空回放队列的 `▶` / `▶ to…`（回放条显示 `queue empty`）、单页时 Delete 页；空列表同时给出下一步提示。
- **弹窗表单**：Buses、Generator、Measurement Setup、Replay setup、Variables、Triggers、Scripts 统一标签列宽、正文与底部提示/错误行之间的细分隔线，以及底部提示/错误的裁剪方式；主操作与危险操作在底部或行尾靠右对齐，字段与按钮在 1024×768 下不互相挤压。
- **顶栏菜单与状态行**：悬停标题高亮，移出菜单栏后清除；打开下拉菜单后悬停其他标题会直接切换（切换时不会
  先闪亮第一项），`Left`/`Right` 切换，`Esc` 或再次点击当前标题关闭；鼠标移出下拉菜单后菜单项悬停高亮清除。
  按住标题或工具条按钮拖到菜单项松开即选中，拖走再拖回可见菜单项松开仍选中，拖出菜单松开取消；点击标题/按钮后直接松开或仅在按钮内轻微抖动仍保持菜单打开，长菜单贴边夹取后压在光标下时直接松开也不会误选菜单项。
  顶栏最右 9 格是窗口控制按钮；空白顶栏可拖动移动窗口，拖到屏幕顶部最大化、左右边缘贴靠，双击切换最大化/还原，
  拖动窗口四边或四角按整格缩放。
  顶栏菜单只保留 Project / Layout / Setup / View / Help：Project 把新建 / 打开 / 保存放在最前，View 只放
  工作区与主题，Help 放帮助页（完整快捷键表，`F1`）与 About roxy-can；Start/Stop、Pause/Resume、Record
  不在顶栏菜单重复，面板 Clear 也不在 Setup 菜单重复。
  紧接菜单的下一行同时放 Start/Pause/Resume 合并符号键（停止时 ▶、运行中 ⏸、暂停后 ▶ 恢复）、独立
  Stop 符号键（■，停止时灰显禁用且不接收点击）、始终显示 `● REC` 的录制按钮（录制中红色强调）、Mode 工具条与实时统计（Frames / 帧率 / Trace ring / Sim time /
  Bus mode；Frame rate 标签不显示，数值固定宽度右对齐保证位置稳定：Frames 9 格、帧率 8 格、Trace ring 9 格、
  Sim time 8 格，均按“整数位 + 小数点 + 小数位”的总字符数计算，后接 `f/s` / `s` 单位）；
  符号按钮不显示文字但保留颜色区分（Start 绿、Stop 黄、Resume 黄、Pause 普通）。
  Panel 页也保留这行工具条/统计（及回放条）。状态/信息行位于工具条/回放条下方、工作区上方（不再在底部），不再重复 Record 状态；双栏时该行分栏位置有专用 1×1 方块调整左右栏宽，单栏隐藏。回放模式下 Replay 控件与进度轨共用再下一行，进度轨占据
  控件右侧剩余宽度，不单独占行。回放条上的倍速按钮只显示 `1x ▾` / `Fast ▾`；`▶ 1 s` 是分体按钮，
  点击主体按当前时长播放，点击右侧 `▾` 或右键按钮打开同一个时长预设菜单；`▶ to…` 打开目标时间输入
  弹窗，确认后播放到该时刻；Replay setup 不在回放条中，统一在 **Setup → Replay setup**。
- **搜索行**：Trace / Messages / Graphic / Values / State / Messages stats / SOME/IP 在正文
  上方带 Search 输入框（点击或聚焦输入）；Trace 查询支持 `id:` / `name:` / `data:` / `dir:` /
  `bus:` / `addr:` / `kind:`，前缀 `-` 排除；其余做子串过滤。搜索文本是会话状态。
- **信号选择器搜索**：Values / State 的 `+ Add`、Graphic 与 Panel Value 的两栏传输式选择器、以及 Bar/Lamp/Setpoint Source / Sysvar 的单选选择器都支持筛选；两栏选择器左右栏各有独立筛选框；
  自由文本和 AND 组合的字段过滤：`bus:<总线>`、`msg:<报文>`、`ecu:<发送节点>`、`sig:<信号名>`、
  `unit:<单位>`（`message:`/`signal:`/`sender:`/`name:`/`channel:` 为其别名）；字段冒号后（如输入
  `bus:`、`msg:`、`ecu:`）会在搜索框下方弹出 IDE 风格候选框：用 `↑`/`↓` 或鼠标悬停选择候选，
  滚轮只滚动候选窗口（3 行）并保持当前选中项不变，
  `Enter`/`Tab` 或鼠标点击采用并自动补空格继续输入下一个字段；`Esc` 先关闭候选框，再按一次关闭
  选择器。搜索行下方右侧显示过滤后的数量，未命中时提示可用字段语法。
- **高级 Filter 树**：Trace / Messages / Graphic / Values / State / Messages stats 的搜索行
  右侧有 **Filter** 按钮（有激活条件时显示数量并高亮），打开弹窗编辑共享的 AND / OR / NOT
  条件树：可添加规则或嵌套组（最多 3 层）、通过下拉菜单选择字段、操作符与 AND/OR（文本字段支持 contains /
  does not contain / equals / is not，数值字段支持 equals / is not / ≥ / ≤ / > / <）、
  点值直接输入、删除节点；组行的 NOT 也使用勾选框。空规则和空组自动忽略。左侧 Saved filters 可按 scope 载入、改名
  保存或更新、删除命名筛选。Apply 后与快速搜索及 Measurement Input filter 叠加生效；
  各面板 filter 与命名筛选库保存在工程 workspace 的 `nativeFilters` 段。
- **Input filter 与断开**：在 **Setup → Measurement setup** 管理观测器面板实例、Recorder 与可嵌套命名 Filter。左侧树以 `Simulation / Replay` 为数据源根节点：
  未分配 Input filter 的面板/Recorder 直接挂在根下，Filter 作为父子树挂在其下并带上分配给
  它的面板/Recorder。选中 Filter 后在右侧 Inspector 编辑 Name / Text / Parent，或用
  `+ Filter` / `+ Child` 新建顶层/子 Filter；也可把 Filter 行拖到另一个 Filter 上嵌套（禁止
  移入自身分支，错误显示在弹窗底部）。选中面板或 Recorder 后在 Inspector 分配 Filter、切换
  Disconnect/Connect；或直接把面板/Recorder 行拖到 Filter 行上分配；拖到根节点
  `Simulation / Replay` 上解除 Filter（子 Filter 则移到顶层）。拖拽时顶部横幅显示拖动项与
  目标动作，可落点行显示 `nest / assign / direct / top` 短标记；当前悬停目标用高亮底色、
  粗外框和下划线突出，非法落点用错误色外框并显示 `blocked` 与原因。分支上每一级非空 Filter
  文本按 AND 生效，单级文本内仍是 OR 列表；任一级 Filter 被禁用时，该分支上的面板显示
  Disconnected 占位、Recorder 断开。Filter 文本是 `100`、`CAN1:3F4x`、`FR0:13`、
  `ETH0:0800` 这类 CAN id / 通道 / FlexRay 槽号 / Ethernet flow 列表（空文本表示该级匹配全部）。
  Ethernet token 必须写 `ETH<总线>:<EtherType 或 *>`，后接可选的 `:vlan=<id|none>`、
  `:src=<12 位十六进制 MAC>`、`:dst=<12 位十六进制 MAC>`、`:len=<EthFrame::len() 载荷字节数>`；
  未写字段不限制，例如 `ETH0:*:vlan=100` 匹配 ETH0 上 VLAN 100 的全部帧，
  `ETH1:0800:vlan=none:len=4` 匹配 ETH1 上无 VLAN、IPv4、4 字节载荷的帧。Filter 对 Trace /
  Messages 按帧地址过滤（Ethernet 行按完整 flow 匹配），对 Graphic / Values / State 按信号地址
  过滤；Recorder 的 CAN / FR / Ethernet 三套白名单互相独立，只写 CAN/FR token 时 Ethernet
  sidecar 仍记录全部流量，写 ETH token 后被拒帧计入 Filtered 且不会创建空 sidecar。这些分配、
  嵌套关系和 Filter 文本随工程保存，旧的扁平工程按顶层 Filter 兼容加载。
- **主题与窗口**：`Ctrl+T` 或 **View → Theme** 在 Roxy / Orange / Dark 三套主题间循环切换，并记住选择（下次启动首帧即恢复）。
  Roxy 是默认主题：灵感来自 `Roxy.jpg` 角色的低饱和冷蓝配色，Mist `#F4F6FB` 页面底、White `#FFFFFF`
  卡片/输入/弹窗、`#E9EDF6` / `#EDF0F7` / `#DDE3F0` 冷中性表面、`#C9D2E5` 柔和长春花蓝选中行、`#1B2233` /
  `#121826` 墨蓝正文、`#4E586C` 可读次级/禁用文字、`#B9C3D6` / `#D8DEEA` 边框；深去饱和海军蓝 `#1E2840`
  主按钮配浅色文字，长春花蓝 `#5D6BA8`（hover `#4E5C93` / focus `#56649E` / tint `#DCE2F3`）仅做小面积强调，
  语义色用 muted `#557D6E` / `#9A6A45` / `#A84E55` / `#5878A8`，保留克制、可读性优先的层次与窄边距/直角风格，
  而不是高饱和“科技蓝”。所有矢量滚动条的轨道改用当前主题页面背景、滑块改用原轨道基色并按 0.40 半透明呈现，外圈加主题边框（`ThemePalette::scrollbar_style()`）。Orange 是原浅色主题（实测 Claude/Anthropic 暖纸配色：Ivory `#FAF9F5` 页面底、White `#FFFFFF`
  卡片/输入/弹窗、Cream `#F5F4ED` / Parchment `#F0EEE6` / Oat `#E8E6DC` 中性表面、Ink `#141413`
  正文与主按钮 + Ivory 文字、`#5E5D59` 次级文字、`#D1CFC5` / `#DEDCD1` 边框；Clay `#D97757` 仅小面积强调，语义色用 muted
  Olive `#788C5D` / Sky `#6A9BCC` / Error `#BF4D43`，禁用控件文字仍保持可读）；Dark 保持深蓝高对比。
  颜色按语义角色克制使用：面板标题栏统一使用主题中性 header 底色，左侧面板名 + 右侧 ▾ 菜单及其后的页眉操作按钮平时不加粗、无特殊背景、悬停加粗（禁用操作灰显），语义色只用于总线、收发方向、状态/告警与数据强调，
  总线按 CAN / FlexRay / Ethernet 着色，状态栏、工具条、收发方向、弹窗标题与 Buses 详情使用
  对应角色；底层只保留少量固定色槽，由 Roxy / Orange / Dark 主题映射到具体 RGB，控件不直接写颜色。
  全屏/最大化时角色网格以外的剩余像素区域也填充
  当前主题背景色而不是黑色；主题（`theme=roxy|orange|dark`，旧 `light` 值按已改名的 Orange 读取）与窗口位置/大小/最大化状态一起写入同一个
  `%LOCALAPPDATA%\roxy-can\window.state`，共用 canvat 状态文件机制。最近打开的 8 个工程保存在
  `%LOCALAPPDATA%\roxy-can\recent-projects.json`，可在 **Project** 菜单直接重开或清除。
  未修改时点击窗口右上角关闭立即退出；有未保存改动时先弹出 Save / Discard / Cancel。

## 打开工程、样例与录制

- **Project** 菜单：New project（Ctrl+N；丢弃/保存当前改动后重置为空白无标题工程：无总线、无 DBC，
  恢复默认观测面板与默认双栏布局，保留最近工程列表并清空未保存标记）/ Open project… / Save /
  Save as… / Recent projects（最近工程列表，点击直接打开；不存在会提示并从列表移除；含
  Clear recent projects）/ Sample project（弹出系统文件夹选择器，在所选目录
  下创建 `roxy-can-sample/` 示例工程；取消不会改动当前工程）/ Quit。
  样例工程生成在用户文档目录下的 `roxy-can-sample`（已有则复用），带
  `databases/sample.dbc`、`scripts/body_ecu.rxcan`、3 条发生器背景信号（EngineSpeed /
  ThrottlePos / VehicleSpeed）与一个 BandSet。Standard 工作区默认同时显示 Trace、Messages、
  Graphic、Values（3 行背景信号）和 Calibration；Panel 页 `Car lights` 含 Button
  `Toggle lights`（发送 `LightSwitch` 0x501）、Lamp `Left light` 和 Value `Right light`
  （均读 `LightStatus` 0x502）。
  - **车灯演示**：点 Start 后切到 **View → Workspace → Panel page**，点 `Toggle lights`；脚本
    收到 0x501 后按闪烁间隔发送 0x502，Lamp 与 Value 随左右灯亮灭切换。再次点击关闭车灯。
  - **CCP 标定**：切回 **Standard workspace**，Calibration 已预置 VALUE `FlashInterval`
    （地址 `0x2000`，U16 LE，factor 1 / offset 0，单位 ms，范围 50–2000，默认 500）。
    `Connect` → `Read all` 读到 500 ms，`Write phys` 写入新间隔（例如 200）后脚本立即按新节奏
    闪烁，`Restore` 还原读取到的 baseline。该脚本是最小 CCP 2.1 从站（CONNECT / GET_CCP_VERSION /
    EXCHANGE_ID / SET_MTA / UPLOAD / SHORT_UP / DNLOAD / DISCONNECT），模拟内存 0x2000..0x20FF
    对应脚本 `bytes(256)`；每次 Start 后内存重新初始化为默认 500 ms。这是 CCP 标定链路演示，
    不是 UDS 诊断功能。
- **录制来源统一由 Replay setup 管理**：在 **Setup → Replay setup**
  用 `Add file…` / `Add folder…` 添加 ASC / BLF / PCAP / PCAPNG 或录制目录；点选 Recording files
  中的文件只是预览（Analyze / Channel map），不决定播放；双击文件会把它加入 **Playback queue**。
  必须把录制加入 **Playback queue** 才能回放：单项队列就是单文件回放，多项时 Start 从第 1 项
  依次回放到末尾，每项作为一个独立回放趟（Trace/统计重新开始）；手动 Stop 会取消后续项。
  **队列为空时按 Start 不会播放当前预览文件，而是在状态行提示先到 Replay setup 添加录制**，
  播放来源只有队列一个。拖入录制文件也会加入 Replay setup 的已保存来源并打开该窗口。

## 运行模式与测量状态

- **Run mode**：Simulation 由发生器/脚本/硬件供流量；Replay 由当前录制供流量。工具条 **Mode**
  菜单只切换 Simulation / Replay；录制来源统一在 **Setup → Replay setup** 选择。Start/Stop、
  Pause/Resume 与 Record 只在工具条（及 F5 / F9 快捷键）提供，顶栏不再保留重复的 Run 菜单。
- **Bus mode**（Buses 内）：Local only 保持挂载但不收不发；Real bus 让挂载的 CAN/FlexRay/
  Ethernet 端口真正收发；Replay 固定为 Wire-free。Run mode 决定数据来源，Bus mode 决定硬件
  是否上线，二者独立。
- **测量控制**：工具条把 Start 与暂停合并为一个纯符号键：停止时显示 ▶ Start，点击开始后变为
  ⏸ Pause，点击暂停后变为 ▶ Resume，再点恢复回 ⏸；旁边独立的 ■ Stop 点击后回到停止状态（▶），
  F5 仍切换 Start/Stop、F9 仍切换 Pause/Resume。Start/Pause/Resume/Stop 均只用符号并保留颜色；已停止时 Stop 灰显禁用且不产生点击命中。
  Record、Mode 仍在工具条；开始前将
  系统变量复位为初值。暂停可从工具条或 F9 触发（Trace 页眉不再放暂停按钮）：暂停时整场
  仿真停在当前时刻，发生器/脚本/触发器不再发包，回放不前进，Trace、录制、聚合统计不再接收新帧，
  硬件接收也不轮询；恢复后从原时刻继续并跳过暂停墙钟区间。回放的 Play for / To 完成时仍按核心语义
  自动暂停。状态栏显示运行消息、FPS 等信息；工具条与统计条显示 Frames / 帧率 / Trace ring /
  Sim time / Bus mode（Record 状态只由始终显示 `● REC` 的工具条录制按钮以颜色区分）。
- **录制**：工具条 `● REC` 按钮切换当前 Recorder 的录制；各 Recorder 的独立 Start/Stop 在
  Measurement Setup 选中 Recorder 的 Inspector，或放在布局槽位里的 Recorder 面板上。回放模式不录制。

## Buses 窗口

- **硬件探测隔离与异步刷新**：打开 Buses 不再同步等待驱动；弹窗先用缓存结果立即打开，后台线程再启动
  Kvaser / Vector / Npcap 子进程探测（各 5 秒超时），期间显示 `Probing…` / `Probing CAN hardware…`，
  完成后自动刷新硬件下拉。点击 `Probe hardware`（或 F5）同样启动后台硬件探测，界面不再等待驱动子进程；
  某个厂商驱动 DLL 崩溃、挂起或返回异常数据时，只在对应硬件行显示
  `hardware: Kvaser/Vector/Ethernet: ...` 并保留其他厂商结果，不会让主程序退出。
- 左侧总线列表，右侧选中总线详情；列表行、工具栏、详情动作、节点开关、费率下拉、删除确认都支持
  鼠标点击，列表与详情支持滚轮滚动；`+ CAN` / `+ FR` / `+ ETH` 添加总线，删除总线前确认并自动
  重映射观测器/过滤器/生成器引用。详情里的动作不再用 `[...]` 包装：Rename / Remove / Detach / Toggle
  与 Remove bus 直接显示为带底色和强调色的可点击按钮；节点行的 `sim` / `off` 用 canvat `View::outline`
  画小边框徽标，后面的节点名与条目数保持普通文字但整行可点击，点击切换 `sim` / `off`（行为不变）。
- CAN：Bitrate / FD data phase 的值显示为带 `▾` 的按钮，点击后菜单紧贴按钮下方展开；
  DBC/ARXML 绑定/移除（`+ Add description…` 为按钮，文件选择器支持多选，一次绑定多个 DBC/ARXML/FIBEX；ARXML 多 cluster 逐个选择后自动继续处理剩余文件），节点 Simulated/Offline 开关，
  硬件通道通过 **Adapter** 下拉菜单选择或 Detach，Bus mode 选择。
- FlexRay：FIBEX/ARXML 描述绑定/移除（FIBEX 文件使用 `.xml` 后缀，按根元素识别；同一槽按周期相位或 A/B 通道承载的多帧及同名信号按帧分别保存），详情页 `ECUs` 列出描述中声明的 ECU 及 FIBEX `OUTPUT-PORT` / ARXML OUT PDU 组绑定的发送帧，端口通过 **Channel** 下拉菜单选择或 Detach，Bus mode。
- Ethernet：ARXML/FIBEX 矩阵绑定，live port 通过 **Port** 下拉菜单选择或 Detach，`FRAME-LENGTH`
  开关，Bus mode。
- 硬件通道选择与 Bitrate / FD data phase 共用同一款带 `▾` 的 canvat `DropdownButton` 风格按钮和下拉菜单
  （不再使用单独的白色 `SelectState` 输入框），支持鼠标点选、悬停、滚轮与键盘 Up/Down/Enter/Esc；
  菜单锚定在按钮下方展开，不再把所有探测到的硬件平铺在详情里。
  名称编辑与硬件刷新（F5）在详情内；错误与确认提示留在弹窗内。`--vector-probe` 等命令行可独立
  探测硬件，见 `README.md`。

## Interactive Generator

`Setup → Generator`：

- TUI 式三块布局：左侧按 CAN / FlexRay 总线与 Replay blocks 分组；右侧上方是对齐列表格的
  条目总览（CAN：On / ID / Name / Cycle / FD / BRS / Src；FlexRay：On / Slot / Name / Every /
  Node / Flags；Replay blocks：On / Name / Bus / Node / IDs / Frames / File），当前选中行以整行高亮
  表示（不再额外画左侧三角标记）；下方是选中条目的紧凑详情/编辑区。点击行选中条目，`Up/Down` 切换分组，
  `PgUp/PgDn` 在条目间移动，滚轮分别滚动分组、条目表和详情。
- CAN / FlexRay 条目：表格内直接点击 On / FD / BRS 勾选框（canvat `CheckboxState`）；详情区编辑 Cycle/Every、Hex、Sources
  展开后的激励参数（lo/hi/period/phase，Random 带 redraw，Step 带 seq）或 Static values；
  CAN 与 FlexRay 条目都支持 Sources 列表、`+ Add source…`、Static values 物理值（按当前统一模型编码；
  纯 CAN ARXML 无需 DBC 也会进入生成器目录并支持静态物理值），FlexRay 静态值/激励源按槽位描述和信号量程编码；
  每个激励源的波形种类（Ramp / Sine / Step / Random / Triangle / Counter）用下拉菜单选择，不再点一次换一种；
  All on / All off、Simulate nodes；可搜索的 Add message / Add slot / Add source 列表；Remove。
- Replay blocks：表格显示启停/总线/节点/IDs/帧数/文件名；详情区新增、复制、编辑（名称、总线下拉、
  可选节点过滤、可选 hex id 过滤、ASC/BLF 日志）、启用/停用/移除；新块默认停用，装载失败时
  停用并就地显示原因。只在 Simulation 生效。
- 输入校验失败留在字段旁/弹窗内，不能静默截断载荷。

## Measurement Setup

`Setup → Measurement setup`：单一树形管理器 + Inspector（不再区分 Recorders / Pages 标签）。

- **工具条与布局**：顶部 `+ Filter` 新建顶层 Filter，`+ Child` 为选中的 Filter 新建子级；`+ Trace` /
  `+ Messages` / `+ Graphic` / `+ Values` / `+ State` / `+ Recorder` 新建多实例面板或 Recorder
  （新实例默认隐藏在布局之外，可在 Inspector 的 Slot 下拉中放入当前布局槽位或与已有槽位交换）。
  Recorder 是特殊的 Measurement 面板类型：可在 Standard 工作区槽位中显示状态、文件、Input filter、
  Written / Filtered / Errors、最近写入错误与 Start/Stop、Connect/Disconnect，槽位页眉菜单也可直接选择
  已存在的 Recorder 面板。删除 Recorder 时其占用的槽位自动落到剩余 Recorder（或其它可用面板），
  最后一个 Recorder 不可删除。
- **数据流树**：左侧是一棵以 `Simulation / Replay` 为根的数据流树，右侧 Inspector 随选中项切换。
  根节点下直接挂未分配 Filter 的面板/Recorder 与顶层 Filter；Filter 下挂子 Filter 和分配给该
  Filter 的面板/Recorder，全部用 `├─ / └─ / │` 树线缩进显示。行右侧显示当前布局槽位（或 `hidden`）、
  `off`（断开/禁用）或 Recorder 的 `REC`。选中根节点的 Inspector 显示总量、规则提示与观测计划。
- **Filter 树**：按父子缩进显示，行首 `▾`/空格对齐、canvat `CheckboxState` 勾选框切换启用；右键或 Inspector 的
  `Enabled` 勾选框可切换启用状态，并提供 `+ Child Filter`、Edit Name/Text、用 Parent 下拉改父级（不能选自身或后代）、Delete。
  Delete 一个父 Filter 会把其子级提升到同一父级，并把直接分配给它的面板/Recorder 迁到该父级
  （顶层删除则清空分配）。选中 Filter 时 Inspector 显示路径、有效过滤文本、启用链状态与
  被多少面板/Recorder 使用。
- **Panels**：列出全部面板实例（含未出现在当前布局的 hidden 实例）；多实例 Trace / Messages /
  Graphic / Values / State 可改名、删除（每类至少保留一个，删除后所有布局槽位中的引用替换为
  剩余实例）、用 Slot 下拉放入当前可见槽位、分配命名 Filter、显式 Disconnect；单实例面板可
  分配 Filter 与断开。
- **Recorders**：与面板同列在数据流树中，可拖到 Filter 上分配；Inspector 提供 Name / File /
  Ids/FR/ETH、Filter 下拉、Slot 下拉、Start/Stop、Connect/Disconnect、Delete，并显示 State / Last、
  当前录制的 Written / Filtered / Errors 与最近写入错误；每次重新打开录制文件时运行计数清零。
  禁用 Filter 会停用分配在该分支上的 Recorder；分配命名 Filter 或修改其文本会同步到使用该
  Filter 的 Recorder。录制过滤和 Filter 文本随工程保存。
- **观测计划校验**：打开 Measurement Setup、修改 Filter/Filter 文本或开始测量时重新编译只读
  Observation Plan：校验 Filter 文本（非法 token）、Filter 树缺失父级/成环、面板/Recorder 分配
  的缺失 Filter、未使用 Filter、高级 Filter 字段/操作符/数值、Trace 快速查询前缀、未绑定的
  Recorder Filter 文本、Computed 表达式/无效 pinned 引用/派生循环，以及 Trigger 引用的派生通道、
  SysVar、Recorder 与 Generator 发送目标。根节点 Inspector 显示问题列表，Measurement Setup
  底栏显示摘要与首条原因；开始测量前所有问题写入 Write 窗口并在成功启动后留在状态行摘要中，
  不会阻塞启动。
- **拖放与菜单**：Filter 行拖到另一个 Filter 行上嵌套；面板或 Recorder 行拖到 Filter 行上
  分配（反过来把 Filter 拖到面板/Recorder 也可）；把面板/Recorder 或子 Filter 拖到
  `Simulation / Replay` 根节点可解除 Filter 或移到顶层；`Esc` 取消正在进行的拖拽。树使用
  canvat `TreeState`：整行（整个树窗格宽度）都是落点区域，行间空白按最近行吸附，拖到上下
  边缘会持续自动滚动；展开/收起后可直接拖到折叠的 Filter 上分配并自动展开。拖拽期间顶部
  显示拖动项/目标/动作横幅，所有合法目标带 `nest / assign / direct / top` 标记；悬停目标
  高亮底色 + 粗外框 + 下划线，非法目标错误色粗外框 + `blocked` 与原因。所有 Filter 下拉按
  树序显示完整路径，禁用分支标 `(off)`；当前分支任一祖先禁用即显示 `off` 并断开。列表支持
  滚轮与方向键/PgUp/PgDn/Home/End/Left/Right。
- 嵌套 Filter、面板/Recorder 分配、显式断开、Recorder 分配保存在工程 `workspace` 的
  `nativeMeasurement` 段；面板实例本身属于工程窗口配置（改名/增删计入工程未保存改动，随 Save
  保存）；Recorder 槽位与动态布局一起保存在 `nativeWorkspace` 段。

## Calibration（CCP）

- **打开方式**：Calibration 是单例面板，只能由用户在槽位页眉 **▾** 菜单中手动选择；不会自动占用槽位，也不出现在 Measurement Setup 的新面板列表中。需要同时满足：工程里至少有一路 CAN 总线，且测量正在运行（未暂停），才能发送 CCP 请求。
- **布局**：面板操作按钮统一放在槽位页眉（Connect/Disconnect、Read all、Restore all、+ Add、Edit、Delete、Load A2L…），正文顶部是连接设置与状态，主体左侧是 VALUE 列表、右侧是选中项详情（竖线分隔），错误/操作结果只在有内容时占用反馈行。
- **连接栏**：顶部选择 CAN 总线（下拉菜单）、填写 CRO/DTO CAN id（十六进制或十进制，支持标准/扩展 id）与 station address；`Connect` 依次发送 CONNECT、GET_CCP_VERSION、EXCHANGE_ID，收到 ECU 的肯定应答（CRM 返回码 0）后显示 `Connected · CCP x.y · <ECU id>`，`Disconnect` 发送 DISCONNECT（失败或超时原因就地显示在状态行下方）。超时与重试次数使用工程保存的配置（默认 500 ms、重试 2 次）。
- **手工 VALUE 参数**：`+ Add` / `Edit` / `Delete` 维护工程内的 VALUE 定义：Name、Address、类型（U8/I8/U16/I16/U32/I32/F32/F64）、字节序（LE/BE）、factor、offset、单位、min/max（物理值范围，留空不限制）和 Read-only。字段在面板右侧表单中编辑，保存前检查名称唯一、factor 非零、min ≤ max；错误留在表单底部或对应输入框旁。
- **A2L 导入**：`Load A2L…` 用文件选择器读取 `.a2l`，解析标量 `VALUE` `CHARACTERISTIC` 并自动填充现有 VALUE 模型：ECU 地址、`RECORD_LAYOUT` `FNC_VALUES` 的数据类型（U8/I8/U16/I16/U32/I32/F32/F64，position 1、DIRECT 寻址）、`MOD_COMMON` / `RECORD_LAYOUT` 的 `BYTE_ORDER`（缺省按 ASAP2 默认）、`COMPU_METHOD` 的 `IDENTICAL` / 线性 `RAT_FUNC` / `LINEAR` 系数换算为 factor/offset、单位、物理限值（旧式位置字段与 `LOWER_LIMIT` / `UPPER_LIMIT` 均支持）及 `READ_ONLY`。CURVE/MAP/ASCII 等非 VALUE 类型、非线性转换、BIT_OPERATION/BIT_MASK、AXIS_DESCR、非零 `ECU_ADDRESS_EXTENSION`、未知或非标量 layout 不会静默丢弃，而是跳过并在消息行汇总数量与首个原因；没有任何可导入项、解析失败或名称重复时保留原定义不变。导入前须关闭 VALUE 表单并保持断开状态，成功后替换全部 VALUE 定义、清空旧 baseline/当前值并选中第一项，定义继续保存在 `nativeCalibration`。
- **读写与校验**：左侧列表显示每个 VALUE 的实时物理值、单位与修改标记 `*`，右侧显示定义摘要、baseline 和 `Raw` / `Physical` 输入框。`Read` 读取单个值，`Read all` 读取全部；首次成功读取把 raw 保存为 baseline。`Write raw` 按原始数值编码，`Write phys` 先按 factor/offset 与 min/max 校验再编码；两者写入后都会自动读回校验，读回不一致在控件下方显示期望/实际字节。`Restore` / `Restore all` 把已保存 baseline 写回并再次读回确认；没有 baseline 或只读的值会给出就地错误并保持原值。每次协议操作收到肯定应答后，提示行会把进行中的 `Connecting…` / `Reading…` / `Writing…` 替换为结果（如 `Connected · CCP 2.1 · <ECU id>`、`Read FlashInterval = 500 ms (raw 500)`、`Wrote … · readback verified`）；失败时清掉进行中提示并显示就地错误。
- **协议细节**：核心（`src/ccp.rs`）实现 CCP 2.1 master：CRO/DTO 为 8 字节定长帧，CRO 带递增计数器，支持标准与扩展 CAN id；命令覆盖 CONNECT、GET_CCP_VERSION、EXCHANGE_ID、SET_MTA、UPLOAD、SHORT_UP（ECU 拒绝时自动回退 SET_MTA + UPLOAD）、DNLOAD、DISCONNECT，超时/重试跟随总线时钟推进，CRO 请求与硬件发送走测量正在使用的 CAN 总线与 `BusCommand`/`Snapshot` 路径；同时兼容 CRM 中计数器/返回码两种字节顺序。每次写操作最多 5 字节一帧，F64 会拆成多帧并逐帧设置 MTA。
- **保存**：VALUE 定义、连接配置（总线/CRO/DTO/站地址）、当前 raw 与读取到的 baseline raw 保存在工程 workspace 的 `nativeCalibration` 段，重新打开工程后直接恢复显示，需重新 Connect 才能继续读写。

## Replay setup

`Setup → Replay setup`：

- **Sources**：`Add file…` 用文件对话框多选录制（可一次加入多个 ASC/BLF/PCAP/PCAPNG）；`Add folder…` 用系统文件夹选择器选目录；
  `Refresh` 重新扫描；`Analyze` 对当前预览文件后台读取，按钮和进度条显示百分比，完成后在
  Preview 摘要显示时长、帧数以及 CAN / FlexRay / Ethernet 通道数。已保存的文件夹和文件来源
  按 1..N 编号逐行列出并可 `×` 移除，随工程保存。
- **Recording files**：File / Source / Modified / Size 列表，只列出上面 Sources 中扫描到的
  录制文件；`Source` 列显示它对应的来源编号，长列表用滚动条/滚轮查看。单击一行只把该文件设为
  当前预览（行底色变化 + `●` 标记，其他行留一个空格），用于 Analyze、Channel map 与摘要查看，
  不自动播放，也不作为 Start 的回放来源；双击某个文件会直接把它追加到 Playback queue。
  `Run generators during replay` 勾选框默认关闭，测量中禁用；日志骨架已有的 ID 对应发生器条目保持
  静音。加载/校验错误留在弹窗底栏。
- **Playback queue**：录制列表下方的有序回放队列，也是 Replay 模式**唯一**的播放来源，编号
  1..N；`+ File` 把当前预览文件追加到队尾，`+ All` 把当前列表里的录制按显示顺序全部追加
  （已存在的跳过），`Clear` 清空；每行 `↑` / `↓` 调整顺序、`×` 移除。回放期间队列锁定
  （标题显示 `stop to edit`），当前播放项有 `▶` 标记、当前预览文件有 `●` 标记；回放条同时
  显示 `Queue 2/5`。队列随工程字段 `replayQueue` 保存，重新打开工程后恢复；Start 按 1..N
  自动依次播放，最后一个完成后停止并提示 queue finished；Stop 会取消剩余项。队列为空时
  Start 不播放任何文件，并提示先在 Replay setup 添加录制。缺失或损坏的队列项会记错误并跳到
  下一项。
- **Channel map**：按当前/已保存的来源列出通道编号、帧数与落点；点击目标按钮打开下拉菜单选择
  As-is（按日志编号）/ 各工程总线 / No replay。标题显示已路由数量、未回放帧数与
  录制中不存在的保存行。映射改动立即发送核心并随工程保存。

## Variables

`Setup → Variables` 三个 TUI 标签页（紧凑表格 + Inspector 编辑区）：

- **System variables**：新增、删除、编辑 namespace/name/init/min/max/unit/comment 与 BandSet
  绑定（Band set 下拉菜单选择）；Inspector 把字段分成多行紧凑排列，不再横向溢出；校验重名、
  名称与范围，错误留在输入处；列表显示实时值，可直接编辑运行时值，右侧 `edit / ×` 为文本操作。
- **Band sets**：新建/删除 BandSet，编辑区段上限、是否包含边界（`<` / `≤`）、文字与颜色槽位，
  三者都用下拉菜单选择；颜色按调色板名称显示为 None / Blue / Green / Amber / Red / Purple / Cyan /
  Magenta / Slate 并用对应颜色着色（随 Roxy / Orange / Dark 主题映射），不显示内部槽位编号；
  区段编辑带 `# / Upper / Op / Color / Text` 表头；删除被引用的 BandSet 前确认并清理引用。
- **Computed channels**：新建/编辑派生表达式、名称、单位与 Bands；可从当前目录插入信号引用；
  Save 应用定义，Recompute 从已加载源历史重建，Remove 删除。参数引用 `[Bus:Frame:Signal]` 或
  `[derived:Name]`，表达式支持算术、比较、数学函数与窗口函数，详见 README 与脚本参考。

## Triggers

`Setup → Triggers`：

- 规则表格 + Inspector 编辑器；标题行下方独立工具栏放条件类型下拉菜单 / **Add** / Re-arm all / Export /
  Import；表格列对齐显示 On 勾选框 / 编号 / Condition → Action / fired / last / 文本操作（rearm / copy /
  edit / ×），选中编辑行高亮，表单与 limits 行使用紧凑输入框和文本控件；表单里 Ext / Edge up 等布尔项用勾选框；表单里的条件、动作、
  Recorder（选中/全部）与 SOME/IP Transport 都用下拉菜单选择。支持的条件涵盖 CAN 信号越阈、
  ID 出现、错误帧、周期超时、FlexRay 帧/信号/槽超时、系统变量越阈、派生信号、CAN 载荷字节、
  E2E 与 SOME/IP；动作涵盖录制启停、发送 CAN/FR/ETH/SOME/IP 消息、写系统变量、脚本动作、
  插入标记与清空 Trace。
- 每条规则可编辑条件/动作/冷却/最大次数/pre/post、启用/停用、Copy、Remove、单条 Re-arm；
  全局 limits 与 Re-arm latched 在底部。`TriggerCond` 的锁存语义与 core 一致。
- **Export / Import**：导出全部规则为 `.rxtriggers` JSON；导入逐条校验并在 Triggers 窗口保留
  失败/跳过原因，不静默猜测总线。规则随工程保存，运行态电平与计数不保存。

## Scripts

`Setup → Scripts`：

- 脚本内建提供文本文件 I/O（`file_exists` / `file_read` / `file_write` / `file_append`）与
  按区间原始日志切片 `slice_log(source, out, from_s, to_s)`，可在循环里批量落盘；详见
  `docs/script_language.md`。
- 左侧脚本/节点列表与 `+ New` 表单（名称、总线、绑定节点，总线与绑定节点用下拉菜单选择），可 Rename；Enabled 勾选框是独立运行时
  开关；Remove 前确认。
- 工具栏：Check、Apply、Revert、Template、Load…、Save、Save As…、Remove；Check 只编译并列出
  静态收发事实与装配诊断，Apply 才应用检查通过的源码；未链接 `.rxcan` 文件时不能 Apply 或
  保存工程，错误显示在编辑器附近。
- 编辑器使用 canvat `CodeEditorState` 与 `.rxcan` 适配器（编辑器背景、语法、选区、搜索高亮与补全弹层由 `CodeEditorStyle::from_theme` 从当前主题色板派生，跟随 Roxy / Orange / Dark 主题）：行号、语法高亮、补全（按光标位置确定上下文：`on` 后只列出事件关键字并按前缀过滤，`on message` 后只补当前脚本节点所在 CAN 通道数据库的报文名且含空格名称自动插入字符串字面量，`on can N`/`on extended` 后补 `message`，`on fr` 后补 `slot`，普通表达式内才补函数/局部变量/语句关键字；单字符只按前缀匹配，较长前缀使用前缀优先、子串其次、按序子序列再其次并考虑词边界与间隔的模糊排序；鼠标滚轮只滚动补全候选窗口并保持当前选中项不变）、签名提示、
  outline、诊断/断点（`on message X {}` 光标位于 `{}` 中间时按 Enter 由 `.rxcan` 语言规则展开为多行缩进块，闭括号回到原缩进）；F9 在编辑器中切换断点，`Ctrl+S` 保存当前 `.rxcan` 文件（未链接时走
  Save As），保存工程用全局保存快捷键。支持多光标（`Ctrl+D` 选择下一个相同词/选区，
  `Ctrl+Alt+Up/Down` 上下加光标，`Alt+Click` 切换额外光标，`Esc` 清除额外光标；多光标编辑合并为一个
  undo 步）、软换行（Debug 行右侧 `Wrap` 按钮切换，默认开启；关闭后恢复横向滚动）以及正则搜索/替换
  （`Ctrl+F` 搜索、`Ctrl+H` 替换、`F3` / `Shift+F3` 下一个/上一个，搜索栏 `.*` 或 `Alt+R` 切换正则；
  支持 `$0`/`$&`、`$1`…、`${1}`、`$$` 替换与非法正则就地报错，内置线性时间正则引擎）。
- Debug 区：Debug（arm 等待断点）、Continue、Step（进入调用）、Over（跳过调用）、Out（返回调用者）、
  Pause、Stop、Restart；下方显示 Tests、检查摘要、节点日志与栈/变量信息。切换脚本或关闭窗口会解除调试暂停。
- 右上角帮助按钮打开快捷键与语义说明。`Expand` 展开为内嵌大面板时保留顶部标题/菜单行，`Collapse` / `Esc` 位于其下，不与窗口控制按钮重叠。语言完整说明见 `docs/script_language.md`。

## Panel 槽位视图

Standard workspace 的槽位页眉菜单在常规面板之外列出每个已有 Panel 页，条目为 `Panel · <页名>`。每个槽位独立选择页面，页面以索引保存在该槽位的 `PanelRef` 中，删除 Panel 页时指向该页的槽位关闭、后续页索引前移，重开工程仍保持选择。槽位内不显示 Panel 的页签栏、Edit 控件、Inspector、选择框或拖拽手柄；页面内容区左上角即 Panel 画布原点，按字符格 1:1 显示，不缩放；槽位大于页面时其余区域为空，槽位小于页面时直接按槽位裁剪，不提供滚动。Button / Toggle / Setpoint 仍可 Operate（Setpoint 在当前槽位的输入框内输入，Enter 提交、Esc 取消），编辑 Panel 仍只能切换到 **View → Workspace → Panel page**。

## Panel 操作页

工作区切换只在 **View → Workspace** 中：**Standard workspace** / **Panel page** 两个单选项显示
当前所在页，进入 Panel 后不再在顶栏重复放 Standard 按钮。Panel 是多页面 book：

- 顶栏：在全局菜单、播放工具条/统计与回放条下方是 Panel 页面 Tab 栏：每个页面一个 Tab（当前页
  高亮，点击切换）和 `+ Page` 新建按钮，不再显示 `Panel 1/1 页名` 或 Prev / Next；右键页面 Tab
  打开 Duplicate / Rename / Delete 菜单（至少保留一页，删除禁用）。右侧保留 Edit / Operate 模式切换与
  Export… / Import…；Edit 下第二行显示 Undo / Redo 与 `+ Add ▾` 下拉菜单（展开后选择 Button /
  Value / Bar / Lamp / Toggle / Setpoint 会直接创建对应控件；快捷键 `Ctrl+Z` 撤销、`Ctrl+Y` /
  `Ctrl+Shift+Z` 重做、`Ctrl+C` 复制选中控件、`Ctrl+V` 粘贴并偏移 2 格生成新 id）。Edit 下控件右键
  菜单提供 Copy / Paste / Duplicate / Delete；这里没有名为 Run 的模式，与测量工具条的
  Mode（Simulation / Replay）区分。
- 画布：固定字符网格画布，默认 80×24 字符格；所有 X/Y/W/H 直接以字符格计并在画布上 1:1
  绘制（W=5、H=1 就是 5 字符宽、1 字符高），不再按 8px 网格换算；画幅超出可用区域时按字符
  裁剪，不缩放控件。每页有自己的画幅与控件；`+ Page` 新建空页，`Duplicate` 复制当前页，
  `Rename` 在底栏编辑页名（Edit 下也可直接在右侧 Page inspector 的 Name 编辑），`Delete` 至少保留一页。
- **Edit 模式**：右侧 inspector 常驻；点击控件选中并显示控件属性与底部 Duplicate / Delete，右键控件
  提供 Copy / Paste / Duplicate / Delete；点击画布空白取消选中后显示
  **Page inspector**（Name / Width / Height，可直接设置页面画幅；宽 20–400、高 5–300 字符格，
  缩小画幅时不能把已有控件裁到画幅外，非法值在底栏提示且不生效）；点击并拖动控件移动，拖右下角
  实心方块（`█`）缩放，位置/尺寸按字符格取整并夹在
  画幅与最小尺寸内。页面操作、增删、属性编辑、拖拽移动/
  缩放、粘贴与导入都会进入最多 64 步的撤销栈，Undo / Redo 与快捷键可逐步恢复（并恢复当时的
  选中控件）。类型有 Button / Value / Bar / Lamp / Toggle / Setpoint；Value / Bar 最小尺寸为
  5×2 字符，其余为 5×1；默认尺寸为 Button 12×1 / Value 18×2 / Bar 20×2 / Lamp 12×1 /
  Toggle 14×1 / Setpoint 16×1。
- 属性：所有控件有 Label / X / Y / W / H。Value 加 Sources / Digits / Band set（工程 BandSet 下拉，
  按区段颜色给数值着色）；Lamp 加 Source / Threshold / Color / Level set（绑定 BandSet 时按区段颜色
  多级点亮，未绑定时沿用 Threshold + Color）；Bar 加 Sources / Min / Max / Digits / Level set（按当前
  区段颜色填充）；Toggle 加 Sysvar；
  Setpoint 加 Target（SysVar / Signal 下拉）、Sysvar、Source、Digits、Step、Action。
  Value / Bar 的 Sources 打开两栏传输式多选器（与 Graphic 选择器同样的 Available / Selected 双筛选、
  四个移动按钮、双击移动、右栏上下按钮与拖动排序，但没有 Plot 列）：右栏顺序保存为该控件的
  `"sources": [ ... ]` 数组，并把第一个同步到旧 `"source"` 字段（旧工程只读 `"source"`）；全部
  source 都会自动订阅并清理未再引用的订阅，inspector 显示第一个来源并附 `(+N)` 数量。
  控件内按高度纵向堆叠每个信号 **2 行**：Value 为信号标签/值+单位，Bar 为标签+值+单位/进度条；
  高度增加时显示更多信号，超出当前高度可容纳的行数会被裁剪；只有一个来源时沿用控件 Label 作为
  标题行，多个来源时每块标签显示对应信号/SysVar 的短名。后续会再加大字显示选项（每个信号占 3 行）。
  Lamp/Setpoint 的 Source 与 Toggle/Setpoint 的 Sysvar 仍通过下拉按钮打开可搜索单选选择器
  （信号 / 派生通道 / SysVar 统一列出，首行 `— clear —` 清空，选中即订阅信号以便 Panel 读取实时值；
  输入 `bus:` / `msg:` / `ecu:` / `sig:` / `unit:` 可按字段筛选，弹出的候选框支持上下键或鼠标
  选择、滚轮只滚动候选窗口而不改变选中项、Enter/Tab 采用），不再手输 `sig:` 或 `ns::name` 文本。
  Button 加 Action（None / Script action / Send message 下拉），script 显示 Script / Argument，send 显示
  Protocol（CAN / FlexRay / Ethernet / SOME/IP 下拉）、Bus、目标地址（CAN hex ID / FR slot / ETH frame /
  SOME/IP service hex）；CAN/FlexRay 还可选 Encoding（Hex / Physical），Physical 时以
  `Signal=value; Other=value` 文本填写信号并由统一模型编码（值/字段非法在 inspector 附近报错，导入也校验）。
  Value / Bar 的实时数值按 Min/Max 与 Digits 固定宽度显示，单位列保持不动（Value 无显式 Min/Max 时
  使用信号声明量程；无可用量程时仅保留精度）。
- **Operate 模式**：点击 Button / Toggle / Setpoint 执行动作。Button script 走 `on panel_action`
  （可带 Argument），send 发一条对应协议报文（Hex 模式发原始数据；Physical 模式按统一 CAN/FlexRay
  模型编码物理信号；配置非法或数据 hex/信号文本非法时在底栏提示）；
  Toggle 翻转 SysVar 0/1；Setpoint 在底栏显示文本输入（Enter apply · Esc cancel），按目标写
  SysVar 或信号，并按 Action 触发同名脚本动作。Value / Bar / Lamp 只读显示实时信号、
  派生通道或 SysVar；未绑定/缺失源显示占位。
- **文件**：Export… 保存当前页为 `.rxpanel`（`format: roxy-can.panel-page`, `version: 1`，不写
  控件 id）；Import… 严格校验格式/版本、画幅范围、控件类型、最小尺寸、越界、非法动作与重叠，
  通过后作为新页面追加并自动去重名称；任何失败在底栏显示原因且不改动现有页面。页面随工程文件
  保存，打开工程时整体替换页面 book。

## 主面板说明

### Trace / Messages / SOME/IP

- Trace / Messages 以 `TableState` 虚拟滚动显示（交替行底色由 canvat `TableStyle` 负责）；
  点击列头三态排序，列宽可拖拽（鼠标移到表头列宽边界左右各半格内时显示水平调整双向箭头，拖动/离开/
  取消/失焦后恢复默认箭头）；表格默认只在表头显示列/边缘竖线，数据行内部不画竖线，竖线画在
  单元格边界规则层、不占字符格也不改变列宽；滚轮一格滚动 3 行（Shift+滚轮 3 列），主面板自绘列表、
  弹窗列表、Panel inspector 与信号选择器同样按 3 行滚动；行选择与复制（`Ctrl+C`）按当前表（没有焦点文本输入框时生效）；
  Trace 页眉只有 Clear；Messages / Trace 的 Data 列默认宽 25 格，完整显示 8 字节十六进制载荷并留出余量；Messages 的 CAN 行会把最近一帧相对上一帧发生变化的字节在 Data 列用主题强调色加粗显示（首帧、载荷相同或 RTR 不标，长度增加的新字节算变化；FlexRay/Ethernet 行暂不标）；表格列宽总和装得下时不再预留/显示空白横向滚动条，只有实际横向溢出时才出现并支持 Shift+滚轮/拖动；Messages 页眉 Expand / Collapse / Clear，可一键展开或
  收起全部已解码信号行；展开的信号子行跨整行显示 `信号 = 值 单位  raw  label`，不按列宽截断；
  数值按信号声明的 min/max 与 factor 精度固定宽度右对齐，同一消息的展开子行再按弹性制表符列对齐
  `=`、值、单位、raw 与 label（不同展开消息各自成组），后面的单位列不会随数字位数变化而左右跳动。
  整场仿真暂停在工具条 / F9，不占用 Trace 页眉。
  Trace 混合 CAN / FlexRay / Ethernet 行，FD / BRS 带徽标；Messages 按报文/槽/flow 聚合计数、
  周期、末帧载荷，展开行可看已解码信号；两者搜索行都有高级 Filter 树。
- SOME/IP 表显示时间、ETH 路、方向、service/method、类型、端点、字段摘要与 SD 信息，支持
  快速搜索；未加载描述/无流量时给出下一步提示。
- 每个面板实例的 Input filter 与 Disconnect 由 Measurement Setup 管理（见上）。

### Rate / Messages stats / Bus load / Spec

- Rate 用 12 s 滚动窗画帧率曲线；Messages stats 列出标签/总线/计数/周期/Jitter/负载占比等，
  支持搜索、高级 Filter、排序与 Clear；Bus load 按线上占时加权计算 1 s 窗口负载（FlexRay
  按静态槽长度，无描述时不报占用率）；Spec 把实测流量与数据库声明对账为 Unknown / Dlc /
  Cycle / Missing，支持 Clear。Spec 槽位页眉的 **Rules** 按钮在面板内展开阈值编辑条：
  Tolerance %（整数 0–100）控制周期偏差容差，Grace cycles（整数 1–1000）控制丢失报文静默多长
  声明周期后判 Dropped；点击字段或打开后直接编辑，Tab 切换字段、Enter / Apply 应用、Esc / Cancel
  取消，非法输入在编辑条内提示且保留原值；应用后从下一步测量开始生效并随工程保存。

### Graphic / Values / State

- **Graphic**：页眉 `+ Add` 打开两栏传输式信号选择器：左栏 **Available** 列出当前未加入的信号，右栏 **Selected** 按显示顺序列出已加入信号；左右栏上方各有独立筛选框（支持与单选选择器相同的字段过滤；当前激活框显示主题高亮闪烁光标，未激活框自动显示灰色静态光标，切换焦点后旧光标不再闪烁），中间四个按钮 `->` / `<-` / `>>` / `<<`：`->` / `<-` 移动当前选中行到另一栏，`>>` / `<<` 只移动对应栏**当前筛选结果**的全部行；在任一行上**双击**可直接移到另一栏。右栏右侧 `↑` / `↓` 调整右栏选中行的顺序，右栏行也可按住拖动重排。右栏成员**一定是 Read**（图例始终显示数值、并纳入底部分析表），每行只保留 **Plot** 勾选框控制是否画曲线：取消 Plot 后信号仍留在右栏只读数（用 `◇` 标记），移到左栏才移除；右栏表头 Plot 勾选框只对当前右栏筛选结果全选/取消 Plot，不影响被过滤掉的行。图例右键的 **Mode** 也只切换 `Plot (draw curve)`。页眉切换 Overlay/Stacked、`+ Cur`（中间加游标）、
  `Fit`（缩放到覆盖全部数据跨度的最小预设档）与 `Live/Hold`。搜索行 Filter 右侧显示当前
  `LIVE / HOLD / PAUSED / STOPPED`、时间间隔与精确数据状态（后台精确窗口未返回时显示 `loading`，
  正常精确完成不额外加标记；缺数据/失败才显示 `exact/partial` / `exact unavailable` / `exact failed`；
  有 Reference 时附 `REF ±x.xxx s`），不再有单独的
  提示/状态条行；游标时刻标在图上，A/B 读数/`Δt` 见最大化后的分析区。时间窗是一组按约 1.5 倍率加密的预设档位（100/150/200/300/500/750 ms，
  1/1.5/2/3/5/7.5/10/15/20/30/45 s，1 min、90 s、2/3/5/8/10/15/20/30/45 min，1/1.5/2/3/4/6/8/12/18 h，
  1/1.5/2/3/5/7/10/15/20/30 days），滚轮逐档缩放、Fit 与工程恢复都会吸附到这些档位，
  不会停在 9 s 这类临时数值；页眉不提供时间窗预设菜单（已去掉过长的间隔下拉），当前档位见搜索行 Filter 右侧。时间轴始终显示完整档位跨度：总时长小于窗口间隔或 Live 回放刚开始时，左边界固定在 0，曲线从左向右延伸，右侧未到达的时间保持空白，不再把整条曲线强行 fit 进宽度；窗口满后 Live 跟随播放头，曲线继续向右推进并不断向左平移。回放模式下精确查询只解码到当前播放头，不会提前显示尚未播放的日志帧。用页眉 `+ Cur` 或右键 `Add cursor here` 新增游标 A/B/C…，
  拖动实线游标移动，拖动空白处平移时间窗（拖动只进入/保持 HOLD，到最右端也不自动回 LIVE），
  滚轮按档位逐级缩放；单击不新增游标、双击不自动回 LIVE，回到实时跟随请用页眉 `Live` 或右键
  `Fit all data`；右键游标可
  Center / Remove / Clear，右键空白可 Add cursor / Fit / 清除游标 / 载入或清除 Reference
  （`.asc/.blf` 引用日志或对齐 CSV，虚线叠加；载入后可 **Reference offset…** 编辑参考偏移，
  参考时间 + offset 与实时时间对齐，状态条显示 `REF ±x.xxx s`）。每个信号在自动坐标轴上带阈值触发 marker
  虚线，Stacked 模式每 lane 有独立 Y 轴与刻度，且每 lane 的高度是字符整数倍、最小 2 字符；左侧图例按 lane 顶端对齐，每条信号分两行显示名称与实时值/大小（名称行与对应 lane 顶端同一行；未勾选 Plot 的右栏信号作为 `◇` 读数 lane 排在 Plot lane 之后，不再插入其他 lane 的空白行；Overlay 图例同样用 `◇` 和弱化名称区分），lane 太多超出一屏时 Graphic 可纵向滚动且图例跟随可见 lane（图例/轴区直接滚轮，或任意位置 Shift+滚轮；右侧显示
  矢量滚动条）；Overlay 模式图例高度不够时末尾显示 `… +N more`，不会静默丢掉信号名称，自动轴会先给曲线上下留白，再把两端吸附到
  1/2/2.5/4/5×10ⁿ 的整刻度，因此曲线不会顶到上下边缘。Y 轴刻度只在右侧显示，不画横向刻度
  网格线（Stacked lane 之间仅一条实线分隔，竖向保留时间刻度实线）；曲线与时间网格铺满整个绘图区宽度，右侧只留 Y 轴标签列，不再多出空白列。鼠标仅在移到游标线上时显示水平双向箭头以拖动游标，其余位置保持默认箭头（不再在
  Graphic 内容区悬停时显示拖动小手）；绘图区仍可按住左键拖动平移。左侧图例的彩色圆点/菱形相对面板左边
  空一格对齐。图例右键的 **Mode** 分组提供 `Plot (draw curve)` 勾选框（右栏成员恒为 Read），
  还可 Move up/down、Add to Values/State、选择 `Y: Auto` / `Y: Lock` / `Y: Fit all` /
  `Y: DBC range` 或移除；状态条左侧显示游标读数，图例显示当前值（有活动游标时显示该游标处取值），稀疏采样时按 `show_markers`
  绘制样本点。曲线使用加粗描边（2 px）与高区分度 8 色 series 调色板，在 Roxy / Orange / Dark 主题下都保持对
  表格背景的对比；Input filter 与搜索行可过滤 lane；`Y: Auto` 按可见窗口计算，`Lock` 冻结首次
  显示的轴范围，`Fit all` 只增不减地覆盖整个运行，`DBC range` 使用数据库声明量程（无声明时
  回退观察范围）。Plot 勾选状态随工程保存；时间窗（HOLD 的结束时刻）、游标列表、活动游标与
  Y 轴 Lock 状态随工程 workspace 保存恢复（含高级 Filter 与命名筛选库）。回放已加载日志（非 generator
  注入）时，LIVE 跟随的当前窗口优先从订阅的全帧率 recent ring 同步读取（完整覆盖时保持
  完整的精确数据，不因播放头逐帧移动而反复发起/取消日志查询，避免大文件回放闪烁）；HOLD/平移/缩放
  或 ring 未覆盖当前窗口时仍用原始日志做精确窗口：缩放、平移、切换时间窗或移动游标会异步取消旧查询，
  只读取当前查看窗口（Live 模式下截止到当前播放头）并解码当前可见的 CAN / FlexRay / Ethernet 信号；ASC 按行偏移、BLF 按
  LOG_CONTAINER、PCAP/PCAPNG 按 packet block 与接口/段状态的稀疏索引直接接近目标时间，
  1000 Hz / 0.1 ms 时间戳保持微秒精度。查询中保留该面板上一次精确曲线（按新窗口裁剪显示，
  不拿 sampled 数据顶替）并显示 `loading`，完成后移除加载标记
  （派生通道按依赖源重算，含窗口函数与累计积分/低通的状态边界；纯表达式/窗口函数从视口
  所需前缀起步，累计积分/低通在 worker 按文件/上下文缓存最近 8 个稀疏 checkpoint 状态快照，
  重复缩放可从最近 checkpoint 续算；脚本 `emit_value`/系统变量等无法从日志回源的合成流由订阅
  的全帧率精确历史补齐，该历史未覆盖窗口时对应曲线留空并标 `[no exact data]`，窗口状态标
  `exact/partial` 或 `exact unavailable`，失败原因裁剪显示在状态行）；结果缓存按 LRU/点数上限
  淘汰，不把整份日志或全部信号历史驻留内存。精确窗口内只在显示点预算不足时对真实采样做 min/max
  分桶（保留短峰，不插值、不按毫秒取整），游标取值与 A/B 统计来自同一精确全量窗口，不受采样
  步长影响。未录制的实时输入用每个订阅的全帧率精确历史（不设固定点上限，受总内存预算约束裁剪
  最旧样本）提供精确读数，实时派生同样从源精确历史重算；历史被裁剪到窗口起点之后时不再回退
  sampled，而是标 `exact unavailable`/`[no exact data]`。Graphic 不再使用 sampled 概览曲线或
  `SampleCache` 采样历史作回退。页眉 **Max/Restore** 把当前
  Graphic 占满工作区并在图下方显示 **Live values / Cursor values / A/B analysis**：宽画幅（正文 ≥ 88 格）
  自动排成两列表格（窄槽位回退单列）；有 A、B 两游标时列出每条信号在 A/B 处的值、`Δ` 以及区间内
  min / avg / max / σ / 点数（右栏所有已选信号都会列出；未勾选 Plot 的条目带 `[Read]` 标记），并可点
  **Export CSV…**：回放精确模式按真实采样时间戳输出每个事件时刻的宽表 CSV，实时/仿真模式从
  订阅的全帧率精确历史输出同样的事件宽表（`time_s` 6 位小数秒，不按 10 ms 对齐网格；派生列
  同样按精确源重算；运行时合成流由全帧率历史提供，历史未覆盖区间时导出报错，不再回退 sampled
  对齐网格），单游标显示该时刻读数。绘图区右键在回放日志且已有 A/B 游标时提供
  **Slice raw log to A/B…**，把区间内原始帧按源格式切片为 ASC/BLF/PCAP（复用同一稀疏索引与
  流式读取，不新增第二套扫描器）。
  页眉 `PNG` 或图例/绘图区右键 **Export PNG…** 把当前 Graphic 面板画面离屏渲染并裁剪为 PNG
  （canvat `render_buffer` / `save_png`，保存对话框选路径）。
- **Values**：每个信号一张紧凑三行卡片：首行使用独立表头底色，左侧标签、右侧 raw/min/max 与单位（启用 Bar 时右侧改为进度条），下面两行用 `big_text` 显示大数字；搜索行支持快速
  搜索与高级 Filter；页眉调节列数、清空；`+ Add` 选择信号，右键卡片选 **Settings… (Bands, decimals)**
  打开行设置：可用 `Bands` 下拉菜单选择工程 BandSet（No bands 取消绑定），并选择 Decimals 0–3，
  Apply 后立即更新卡片数字与区段颜色；数值按设定小数位固定显示，整数也补足小数位（如 1 位小数的
  `42` 显示为 `42.0`，0 位则显示 `42`）；右键行还可切换 Bar、上移/下移、移除。
- **State**：按订阅信号历史生成状态区段带，搜索行支持快速搜索与高级 Filter；页眉切换时间窗、
  添加信号、清空；每条信号行显示当前值与本窗口状态带；颜色/枚举规则来自 BandSet 或信号值表。

### Write 窗口

整系统一条滚动输出：节点日志、装配检查 `[check]`、告警、节点停止错误、命令事件与触发记录
（带时间戳与类别样式），保留最近 500 行并虚拟滚动。长行按面板宽度自动折行：时间戳只在首行显示，
续行缩进对齐消息正文；滚动按折行后的显示行推进，每个显示行仍属于原日志行，右键复制/跳转、双击跳转与
导出都使用完整原文。搜索行支持 `kind:<info|warn|error|script>`
（可逗号并列，如 `kind:error,warn`）、`-` 取反、纯文本以及 `0x…` 地址过滤，空白 token 之间为
AND；例如 `kind:error 0x100` 只看带该地址的错误。右键任意行可 **Copy line**、**Jump to 0x… in Trace**
（行内最多前 3 个 `0x` 地址各一项；双击含地址的行也直接跳转）或 **Export Write log…**；
Trace 跳转会写入 `id:0x…` 快速查询并在当前布局没有 Trace 槽位时把首个槽位切到 Trace、解除其他
最大化面板，保证结果可见。右键空白区只有导出；导出为当前过滤结果对应的 CSV（列
`wall_time,kind,text`，本地时间 `HH:MM:SS.mmm`，RFC 4180 转义），空结果/无匹配会失败并在状态栏
说明原因。

## 命令行（无头模式）

```
roxy-can                                  打开 canvat 原生 Standard 工作台（默认）
roxy-can --native --project <p> [--profile <name>]
                                          用原生窗口打开工程
roxy-can --native --replay <log>          用原生窗口载入并开始回放
roxy-can --replay <log>                   无头回放日志，不开窗口
roxy-can --project <p.rxproj>             无头仿真整个工程
roxy-can --project <p.rxproj> --replay <log> --fast
           --test --test-json <report.json> 固定日志全速回放 + 工程脚本/断言回归
roxy-can --check-script <f.rxcan>         校验节点脚本（flag 可重复）
roxy-can --convert <in> <out.asc>         BLF/ASC 转存为 ASC
roxy-can --kvaser-probe                   列出 canlib 可见的 Kvaser 通道
roxy-can --vector-probe                   列出 Vector 通道与总线类型；有 FlexRay 口时试开
roxy-can --vector-probe --fibex <f>       先校验集群描述，再按它配置试开
roxy-can --vector-tx-probe <通道>         在该 CAN 口发几帧，打印驱动回的每个事件
roxy-can --project <p.rxproj> --duration <s>
           --test --test-json <report.json> 无头跑 test() 断言并输出 JSON
roxy-can --export-csv <log> --out <csv>   无窗口导出信号 CSV（--dbc / --fibex 可重复）
roxy-can -h                               完整帮助
```

- `--replay`：用日志作为总线来源，`--speed <n>` 有限倍速（默认 1.0）、`--fast` 走内核 Fast
  模式不限墙钟配速按日志时间全速排空（不能与 `--speed` 同用，固定日志回归推荐使用）、
  `--duration <s>` 到时即停、`--stats <csv>` 结束后导出消息统计。可单独使用，也可与 `--project`
  组合：工程提供 DBC/ARXML、派生信号、节点脚本与观测配置，日志驱动总线并按脚本断言回归；此时
  显式日志覆盖工程里保存的 Playback queue。回放中的工程 Generator 默认静音，工程开启
  Run generators during replay 时才按重叠 ID 静音规则注入。日志自带的 id 会让同名发生器条目不发送，
  不会让两个来源混在一起。
- `--project`：加载工程配置；单独使用时仿真虚拟总线，按工程里保存的条目开关与角色启动，必须配
  `--duration`（没有天然终点）；与 `--replay` 同用时日志提供终点，`--duration` 可选作上限。
- `--profile`：叠加 `profiles/<名>.toml` 的角色覆盖与硬件映射，需配合 `--project`；档案有错
  整份拒绝，中止在任何发送之前。硬件打不开只进状态行，不中止角色覆盖。
- `--check-script`：通过退出码 0，任一失败非 0 并列出 `line N:M`；通过时打印静态收发集与响应
  映射。配 `--dbc`/`--node` 时运行 DBC 装配检查。
- `--test` / `--test-json <report.json>`：无头运行工程并收集 `test()` / `expect_*` 断言，失败时
  退出码非 0。文本报告列出每条断言的运行/失败次数，失败项附带 `line N at T s: ...` 的首次失败
  定位与 expected/actual/tolerance（或帧/次数）详情；Tests 面板与 Write 使用同一份定位/详情。
  JSON 顶层为 `project` / `replay` / `source`（`simulation` 或 `replay`）/ `fast` / `ok` /
  `total` / `passed` / `failed` / `tests`，每条断言含 `node`、
  `file`、`name`、`passed`、`runs`、`failures`、`line`（失败时为首次失败行，通过时为最近行）、
  `failure_line`、`time_s`、`first_failure_time_s`、`last_failure_time_s` 和
  `failure`（`{kind,message,expected,actual,tolerance}`，通过时为 null）。`examples/ci-tests/`
  同时包含 CI 冒烟用的最小仿真工程（`ci_tests.rxproj`）和固定日志回放回归工程
  （`regression.rxproj` + `fixed.asc`）。
- 回放模式不能录制（录回放只是复刻日志）。

## 回放与录制口径

- 回放按日志原始时间轴（ASC 从 0 起算，不归一化），按时间戳顺序调度，不提供随机跳转；倍速
  只缩放墙钟映射，Fast 读到末尾或 Play for / To 目标。原生窗口的 `BusCore` 运行在独立 `bus-core` 线程，
  GUI 只读取快照；Fast 回放由核心线程连续推进，每约 16 ms 发布快照并唤醒界面（目标约 60 FPS），
  Stop/Pause/调速仍可随时响应，界面绘制不再占用核心推进时间。读取跟不上时按已交付数据降速，不跳帧不伪造时间。
  大文件 Fast 按批推进，Trace 环满后按批丢弃最旧帧，不写磁盘临时文件。
- **Play for / Play to** 从当前播放头向前的目标播放并自动暂停；目标在播放头之前会被拒绝。停止
  状态下点按钮会先自动 Start。回放条 `▶ 1 s` 分体按钮的右侧 `▾`（或右键按钮）打开
  10 ms–60 s 时长预设菜单（100/500 ms 显示为 `.1s` / `.5s`，10/50 ms 保持原样），点击主体按当前时长播放；`▶ to…` 弹窗要求输入绝对秒数并确认，
  非法输入在输入框下方提示。
- **Replay bar**（有回放源或 Replay 模式时显示）：倍速下拉（0.5x / 1x / 2x / 4x / Fast，只显示
  `1x ▾` / `Fast ▾`）、`▶ <时长>` 分体按钮、`▶ to…` 按钮、录制文件名（Queue 槽始终显示：播放中 `Queue n/N`、未播放 `Queue -/N`、空队列 `queue empty`），以及嵌在该行右侧的总时长进度轨。
  Replay 行使用固定槽位布局：Queue、时间/状态、速度和播放按钮不随队列出现/消失、
  时间位数或 marker 状态挪动；时间按总时长位数零填充（如 `00.000 s / 60.000 s`），进度轨长度只随
  窗口宽度变化。Replay setup 只在 **Setup** 菜单中。
  进度轨用 `BarStyle` 画填充与触发标记：正在回放时点击播放头前方会播放到该时刻并暂停，点击
  后方只移动图表视图；未回放时点击只移动视图。
- **Analyze** 手动触发后台分析，完成后给出录制末尾时间、帧数与各协议通道行，并即时填充
  Channel map；Analyze 按钮与弹窗进度条显示读取进度。
- **Run generators during replay**：日志时基上注入发生器条目，与日志重叠的条目静音；未分析
  的日志在 Start 时后台补扫，完成前发生器暂停。回放期间不写录制文件。
- **通道映射**：文件内通道编号经 Channel map 指到本工程总线；未映上的 CAN 通道不进入 Trace
  并在状态/Write 报告，FlexRay 无描述 cluster 仍进 Trace 并在 Buses 行标“日志里有这路流量”。
- **录制后端**：`.asc`（CAN/FD/FlexRay/Ethernet）、`.blf`（含 Ethernet 对象）与 `.pcap`
  （仅 Ethernet）；有以太网帧时可写同名 `.eth.pcap` sidecar。文件录制中持续增长；路径相对
  工程落 `Record/`，支持 `{date}` / `{time}` / `{index}` 字段码（按当前实现支持范围）。
- **多 Recorder 与命名 Filter**：每个 Recorder 独立名称/文件/Input filter/Start/Stop，可并行，
  也可各自放入 Standard 工作区槽位作为 Recorder 面板；最后一个不可删除。Filter 文本同时作用于
  分配的 Recorder 与观测面板；Recorder 过滤只影响文件写入，统计/负载/规格仍看全总线。Ethernet
  过滤按完整 flow（总线 / EtherType / VLAN / 源目的 MAC / 载荷长度）作用于 ASC/BLF 的 Ethernet
  行与 PCAP sidecar，被拒帧计入 Filtered 且不会创建空 sidecar。
- **转码**：`--convert <in> <out.asc>` 流式保留时间戳、帧类与载荷。

## 总线统计与规格口径

- **Bus load**：经典帧 `47+8·len` 位、扩展帧 `67+8·len` 位，FD 按数据段速率与 CRC 近似，1 秒
  滚动窗只由新帧推进，错误帧计数并计占时；FlexRay 按静态槽长度 × 宏 tick，动态段不计，缺
  描述/槽时长只计帧不报占用率。
- **Spec**：逐步区间判周期，不受运行平均影响；Unknown / Dlc / Cycle / Missing 四类，持续
  违规只加深计数；FlexRay 用调度表作前提，Dlc 只判载荷短于声明。容差（默认 10%）与宽限
  （默认 3 个周期）可在 Spec 槽位页眉 **Rules** 展开的内联编辑条中修改，保存于工程 `spec`
  配置并在下一步测量生效；Clear 只清违规记录，不重置区间记忆。
- **Stats**：Messages stats 清空只清逐报文计数，不影响负载/规格记忆与过滤器。

## State Tracker / 派生信号 / 系统变量

- **State Tracker**：值不变的历史区段成带，含枚举标签、二进制方波、会话稳定配色与自定义
  Bands（`<` / `≤` 上限区段，编辑器用下拉菜单选择边界与颜色槽位）；默认取 `VAL_` 标签，颜色槽位来自调色板；时间窗页眉用下拉菜单选择预设。
- **派生信号**：详见 README；表达式源以 pinned key 保存，缺失时按当前订阅/总线名回退；缺失
  样本与非有限结果丢点，不填 0；Recompute 从已加载源历史重建；Graphic 精确窗口会按原始日志
  依赖源重算派生曲线（纯表达式/窗口函数按所需前缀起步，累计积分/低通按稀疏 checkpoint 缓存
  状态快照续算；无日志实时窗口从源环形缓冲重算）。
- **系统变量**：`sys_get("ns::name")` / `sys_set(...)` 脚本读写，发布为可观测流；写入夹在
  界限内；开始测量全部复位初值；值仍是数值型。Bands 由工程级 BandSet 引用，最后一段无上限。

## 工程文件

- `.rxproj` 单文件 JSON；描述文件路径相对工程目录，可整体移动。
- 只写当前格式，新增字段带默认值；打开旧工程时旧 Data/Monitor 合并到 Values、旧 Bands 引用
  清空后可重选。
- 恢复不发送：打开工程本身不启动测量，生成器条目的 active 位按文件恢复，回放块默认停用；Start 后
  虚拟仿真按 active 位运行，回放模式默认静音 Generator（工程开启 Run generators during replay 才注入）。
  Replay setup 的来源、Playback queue、Channel map 与 Panel 页面按工程恢复；CLI 显式 `--replay` 时以该日志替换 queue。CAN 硬件挂载随工程保存并自动重连；
  窗口动态布局（列模式、槽位顺序/面板/高度、栏宽）、当前 Panel 页、Panel book、Measurement
  filters/disconnect 与 Calibration 的 VALUE 定义/连接配置/baseline 保存在工程 workspace
  （`nativeWorkspace` / `nativeMeasurement` / `nativeCalibration` 等段）。
- 会话状态不写工程：Trace 选中行、游标位置、快速搜索文本等。
