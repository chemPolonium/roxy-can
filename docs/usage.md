# 使用说明

各面板能做什么、数字按什么口径算、出错时说什么。默认界面是 **canvat 原生 Standard 工作台**：
Focus / Split / Main + side / Quad 四种布局，每个槽位点击页眉 **▾** 选择/移动面板，
Trace / Messages / Rate / Graphic / Values / State / Messages stats / Bus load / Spec / SOME/IP /
Write 主面板可直接操作；`+ Add` 打开信号选择器，右键行 / 图例 / 曲线打开对应菜单，
Graphic 左键设 A 游标、右键设 B 游标或清除。原生窗口快捷键：`Ctrl+O` 打开工程、`Ctrl+S`
保存、`Ctrl+Shift+S` 另存、`Ctrl+R` 打开录制、`Ctrl+T` 切换深浅主题、`F5` 启动/停止、
`F9` 暂停/恢复 Trace、`F1` 帮助、`Tab` 在表格间切换焦点、`Ctrl+C` 复制选中行。
Buses 弹窗已完整可用：选择总线后编辑 CAN 费率（点击 `[cycle]`）、CAN/FR 改名、
添加/移除 DBC/ARXML/FIBEX 描述（ARXML 多个 cluster 时列出可选）、切换 CAN DBC 节点模拟、
Attach/Detach CAN 适配器与 FR 端口、ETH live port 与 `FRAME-LENGTH` 开关、Bus mode
Local only / Real bus、刷新硬件；移除总线前有确认，失败原因留在弹窗底部内联显示。
`Setup → Generator…` 打开交互式生成器：左侧用 Up/Down 或点击切换 CAN / FlexRay 总线与 Replay blocks，
右侧工具栏的 **All on / All off**、**Simulate nodes**、**Add message… / Add slot…** 可批量操作或从
可搜索列表添加条目；条目上点击 `On`、`Cycle`/`Every`、`FD`、`BRS`、`Hex`、`Sources` 编辑开关、
周期、载荷与激励，`Sources` 展开后填 lo/hi/period/phase（Random 另加 redraw，Step 另有 seq）或
直接点 **Static values** 把物理值编码进 base payload；移除条目用行上的 `Remove`。
Replay blocks 区可新增、复制、编辑、启用或移除回放块（名称、总线、可选的 DBC 节点过滤、
hex id 过滤与 ASC/BLF 日志）。文本/数值字段点击进入编辑，Enter 提交、Esc 取消，点击其他控件也会提交当前字段；
非法输入、编码失败和日志加载失败会留在字段旁/弹窗底部与块行下。
Triggers / Variables / Scripts 弹窗和 Panel 页暂未迁到原生窗口，需要时用 `roxy-can --web`。
下面关于布局、面板语义与 Panel 页的说明以 Web 界面为主，原生侧已迁移的主面板沿用同一口径。

旧 Web 界面（`--web`）是固定的 Web 外壳：
Standard 工作区可选 Focus / Split / Main + side / Quad 四种布局，每个槽位用页眉菜单
选面板；顶栏 Standard / 页名切换工作区与 Panel 页。文中“窗口”指对应的 core 观测模型与页面。
总览与快速上手见 `README.md`，脚本语法见 `docs/script_language.md`。左上角 **R** 菜单的 **Sample project** 会生成一份带两条 DBC、一条会周期发帧并响应 Panel 按钮的 `.rxcan` 脚本、一组可复用 BandSet 和一个含数值/条形/指示灯/按钮的 Panel 页的工程，可用来直接查看各功能。**R → Open recording…**（空工作区也有同名按钮；拖入日志和 **Run mode → Choose recording…** 等价）选 ASC/BLF/PCAP/PCAPNG 后立即切到 Replay 并开始播放。**R → Exit**（Ctrl+Q）会先确认，再停止本地 Web 服务并退出程序（终端 Ctrl+C 同效）；未保存的工程改动不会自动写入磁盘。打开/新建其他工程、打开拖入的 `.rxproj` 或退出时如有未保存改动，会统一询问 **Save / Discard / Cancel**（没有工程路径时 Save 先走另存为）。

## 布局与槽位

- **四种布局**：Focus（1 页）、Split（左右 2 页）、Main + side（主页 + 右侧上下 2 页）、
  Quad（2×2 4 页）。顶栏 **▦ Layout** 菜单切换；Alt+1…4 同效。Panel 操作页里该菜单
  隐藏、这组快捷键也不生效（布局只作用于 Standard，切回 Standard 才能换）；工程
  文件记住每种布局各自的页面分配与分隔比例，切换布局不会覆盖另一套配置。
- **每个页一个面板**：页眉左侧的图标是面板菜单（悬停显示页名），只列 **Stream** 和 **Analysis** 两组：Stream 列出 Trace / Messages / Graphic / Values / State 的每个实例，Analysis 列出 Rate / Messages stats / Bus load / Spec / SOME/IP / Write 等单例页面；选中即放到这一页。如果它已经在别的槽位，两个槽位交换；菜单右侧标出它
  当前在哪个槽位。**Values / State / Trace / Messages / Graphic** 可以有多实例，Stream 区
  逐项列出每个实例；新建、改名与删除统一在 **Layout → Pages…** 里完成，
  选中实例后在 **Slot** 下拉里直接分配到某个槽位。Trace/Messages 实例共用全局行数据，
  但各自保存搜索、总线范围、高级 filter、列宽、Input filter 与 Disconnect 状态；Graphic 实例
  各自保存信号选择、时间窗口、游标、搜索、高级 filter、Y 轴模式、Reference CSV、Input filter
  与 Disconnect 状态。Input filter 只决定哪些数据能进入该实例，Plot / Read 的信号表由 Graphic
  自己维护。
- **Pages 管理器**：顶栏 **▦ Layout → Pages…** 打开；状态条的 **Record** 格点击也会直接打开并选中 Measurement Setup 的 Recorder，方便从录制状态一步到录制器/Input filter。左侧先按 **Measurement Setup** 列出
  Filter：展开后能看到挂在该 Filter 下的 Recorder 与观测实例，未分配 Filter 的 Recorder
  列在同一组末尾；把 Recorder 或实例行拖到 Filter 行即可分配，也可在行上右键（或聚焦后按 Menu 键 / Shift+F10）打开 **Assign filter** 菜单直接选 Filter 或 **No filter (unassigned)**；拖到底部 **Unassigned** 区同样解除，
  该区同时显示未分配模块数。下面按 **Stream / Analysis** 两组列出所有实例和单例页面，显示信号数、
  所在槽位或 Hidden。右侧可改名、删除（至少保留一个同类型实例），或用 **Slot** 下拉直接分配到某个槽位；观测实例的 **Input filter** 也在这里改。实例处于 Disconnected 时，面板空状态里的 **Open Input filter in Layout → Pages** 链接会直接打开并选中该实例的 Input filter 设置。隐藏只是不在槽位里，实例、信号与工程配置都保留；
  槽位分配随 workspace 保存。
- **Move to**：页面菜单里的 Move to 把当前页整体移到另一个槽位，同样与目标页交换，
  不会出现重复页或丢页。
- **最大化**：页眉最右的图标把当前页盖住应用外壳；Esc 或再点一次恢复。Graphic 最大化
  时读数表在左侧，其他页按原样铺满。
- **保持固定**：布局只是四种预设，不提供自由拖拽、浮动窗、关闭页或任意嵌套分割；
  未显示的实例/页面随时可以从页眉菜单或 Pages 管理器选出来。
- **窄槽位**：页眉固定一行，工具放不下时这一行横向滚动，不换第二行。页眉动作以图标
  显示（悬停给出名称）；所有清空动作都是二次确认（第一次点变红对勾，第二次才清，
  3 秒不再点自动取消）。Trace 按槽位宽度和当前列宽自动隐藏 Dir / Len / Bus / Name 等低
  优先列，优先保住 Values；Messages 在更窄时隐藏 Bus，Messages stats 同理收起 Bus 与
  Min/Max。需要完整列集时用 Focus/Split 或拖宽分隔条；列图标菜单里手动隐藏的列始终优先。
- **右键**：页签、Trace / Messages / Values / State 行、Graphic lane 与 Panel 编辑画布各有自己的菜单；槽位空白处打开该槽位的面板/移动菜单；顶栏、状态栏等其余空白区打开全局菜单，可 **Start / Stop measurement**。输入框、下拉与脚本编辑器保留系统右键菜单。

## 运行模式与测量状态

- **Run mode**（顶栏，Start ▶ 左侧）：**Simulation** 由生成器供流量并分析总线/硬件流量；**Replay** 由当前录制供流量。它决定“这一趟数据从哪来”。菜单里的 **Choose recording…** 可直接选日志并开始回放，不必先开 Setup。
- **Bus mode**（Buses 的 Bus mode 开关，以及统计条上的 `Bus mode` 格）与 Run mode 正交，只在 Simulation 下决定硬件适配器是否上线：**Local only** 保持挂载但不收不发（仅本会话流量），**Real bus** 让挂载的适配器真正收发线上的帧；Replay 期间固定为 **Wire-free**。它和 DBC 节点角色 `Simulated`（本工具以该节点名义发帧）也不是同一个概念。
- **测量状态**（状态栏左侧）：**STOPPED / MEASURING / PAUSED**。顶栏的 ▶ / ■ / ⏸ 只改变测量状态，不改变 Run mode。
- 状态栏第二段写 `Simulation · <project/log>` 或 `Replay · <log>`，把运行模式和当前数据来源放在一起，避免把两者混成一个“模式”。未测量时 Start 被禁用的话，原因（缺录制、缺总线、核心忙等）会作为一段黄色文字常驻状态栏，不只藏在悬停提示里。
- 顶栏下的统计条一格一项：Frames / Frame rate / Trace ring / Sim time / **Record** / **Bus mode**。Run mode 只在顶栏显示，不在这里重复；**Record** 汇总所有 Recorder 模块的状态（`Off / Armed / REC`），点击打开 Measurement Setup；**Bus mode** 显示 `Local only`、`Real bus · N` 或回放时的 `Wire-free`，悬停说明与 Buses 开关一致。
- Toasts 只做短暂的完成/状态确认；命令、文件选择、导入等失败会留在顶栏下的红色错误条里直到点 × 关闭；命令类失败旁有 **Open Write** 可直接跳到 Write 查详情。Panel 控件校验和弹窗内的导入失败留在控件或弹窗内就地显示。
- 状态栏末尾只留服务地址；轮询频率与 UI 帧率收在它的悬停说明里，不再占一行常驻。

## 命令行（无头模式）

```
roxy-can                                  打开 canvat 原生 Standard 工作台（默认）
roxy-can --native --project <p> [--profile <name>]
                                          用原生窗口打开工程
roxy-can --native --replay <log>          用原生窗口载入并开始回放
roxy-can --web [--port <n>]               打开旧 Web UI（默认 127.0.0.1:2010）
roxy-can --replay <log>                   无头回放日志，不开窗口
roxy-can --project <p.rxproj>             无头仿真整个工程
roxy-can --check-script <f.rxcan>         校验节点脚本（flag 可重复）
roxy-can --convert <in> <out.asc>         BLF/ASC 转存为 ASC
roxy-can --kvaser-probe                   列出 canlib 可见的 Kvaser 通道
roxy-can --vector-probe                   列出 Vector 通道与总线类型；有 FlexRay 口时试开并抽取 2 秒
roxy-can --vector-probe --fibex <f>       先校验集群描述，再按它配置试开
roxy-can --vector-tx-probe <通道>         在该 CAN 口发几帧，打印驱动回的每个事件
roxy-can --project <p.rxproj> --duration <s>
           --test --test-json <report.json> 无头跑 test() 断言并输出 JSON
roxy-can --export-csv <log> --out <csv>   无窗口导出信号 CSV（--dbc / --fibex 可重复）
roxy-can -h                               完整帮助
```

- `--replay`：`--speed <n>` 倍速（默认 1.0）、`--duration <s>` 到时即停、`--stats <csv>` 结束后导出消息统计。日志自带的 id 会让同名发生器条目不发送，不会让两个来源混在一起。
- `--project`：按工程里保存的条目开关与角色启动，必须配 `--duration`（仿真没有天然终点）。
- `--profile <名>`：叠加 `profiles/<名>.toml` 的角色覆盖与硬件映射，需配合 `--project`。工程自己保存的 CAN 挂载先恢复，档案的 `[[hw]]` 再整体替换它；档案没列出的总线会断开。写了不存在的总线 / 节点 / 角色词则整份拒绝，中止在任何发送之前。硬件打不开只进状态行，不中止（角色覆盖独立成立）。
  ```toml
  # profiles/bench.toml —— 被测件是真硬件，其余全模拟
  description = "bench rig"

  [[node]]
  bus = "Powertrain"
  node = "EngineECU"
  role = "Simulated"

  [[hw]]              # 可选：硬件映射（全量声明）
  bus = "Powertrain"
  driver = "Vector"   # 或 Kvaser，缺省 Kvaser
  channel = 0
  ```
- `--check-script`：编译脚本，全部通过退出码 0，任一失败非 0 并列出 `line N:M`。通过时顺带打印静态收发集合与响应映射。配 `--dbc`（可重复）与 `--node` 时，GUI 启动节点那套装配检查照跑（信号引用、发送集对照、漏实现、`set_sig` 范围）。
- 回放模式不能录制（录回放只是复刻日志）。
- 默认启动打开 canvat 原生窗口；`--web` 仍是控制台程序：双击会保留一个终端窗口，服务地址、启动失败原因都打印在那里。Web 模式在普通交互终端里自动打开默认浏览器；以管理员身份运行、或输出被重定向（脚本/代理运行、`cargo run > log`）时不自动打开（前者会启动管理员浏览器，后者会打断浏览器单实例握手，都会弹权限提示），按打印的地址手动打开，`ROXY_WEB_NO_OPEN=1` 可关闭自动打开。

## 仿真节点（脚本编辑器）

- 在 **Setup → Scripts** 里 **+ New script** 新建，再在 **Bind to** 里选 DBC 节点（总线跟随节点，也可保持 unbound）。编辑器在同一个窗口里打开。
- **角色是开关**：所属节点不是"模拟"时脚本不会发送（`on start`、定时器、事件发帧全部被禁止）。未绑定脚本保持未绑定，不会被自动归到某个 DBC 节点。
- 每个节点脚本的源码都存在独立的 `.rxcan` 文件里，`.rxproj` 只保存工程相对路径；源码不写进工程 JSON。**Load…** 链接已有文件，**Save As…** 另存并链接，**Save** 写回已链接文件；三者都只动文件，不会把源码应用到节点。未链接文件的节点不能 Apply，保存工程也会拒绝并说明原因；文件丢失时工程照常打开，节点停用并在编辑器里显示带路径的错误。
- **Check** 只编译并列出静态收发事实与装配层诊断；**Apply** 才把检查通过的源码应用到节点（测量中即时重编译重启该节点）。**Enabled** 是单独的运行时开关，不随保存或检查变化。状态行常驻显示文件/检查/应用三种状态，按钮禁用原因写在附近。
- 编辑器三栏：左栏**大纲**（每个处理器一行，点击跳转）与**收发**（静态事实表：发送集按 DBC 归属标 `*` 本节点 / `!` 他节点 / `-` 不在库，接收集、系统变量、响应映射）；中栏源码与日志；右栏**函数 / SysVar / 报文 / FlexRay** 四个插入页——FlexRay 单独一页是因为它长（一个真实集群动辄上百个槽），每行写成"`名字 (FRn)` slot N · 帧名"，点选插入 `fr_sig(n, N, "名")`，三个参数都不用另开窗口去查。输入 `Message.`、`FR0.`、`FR.集群名.`、`ETH0.`、`ETH0.帧名.` 或 `ETH.集群名.帧名.` 会自动列出名字；**Alt+/** 手动唤出补全（Ctrl+Space 在中文输入法下是切换中英文的快捷键，所以不用它）。
- 源码区基于 CodeMirror 6：行号、语法高亮、搜索/替换（Ctrl+F）、括号匹配与自动闭合、代码折叠、撤销/重做，并跟随应用的明暗主题；**Tab 接受选中的补全项，没有补全时缩进**，Shift+Tab 反缩进，F9 断点，Alt+/ 补全，Enter 接受选中的补全项。右上角 **?** 打开快捷键说明；编辑区内 **F9** 只切换断点，不会启动/停止测量；**Ctrl+S** 只保存脚本文件（未链接时走 Save As），不会保存工程。保存工程用 **Ctrl+S**，或在左上角 **R** 菜单里选 **Save project**；弹窗或菜单打开时全局快捷键暂停，由当前窗口自己处理按键。
- 事件：`on start`、`on message <id>`（`*` 收所有数据帧）、`on extended message <id>`、`on fr slot <槽>` / `on fr <路> slot <槽>`（FlexRay 帧到达；不写路号就是所有路）、`on errorFrame`、`on timer <ms>`（周期）、`on timer "名"`（一次性，`set_timer` 武装、`cancel_timer` 取消）。
- **FlexRay 事件里的帧上下文**：`frame_id()` 是槽号、`frame_dlc()` 是字节数、`frame_byte(i)` 读载荷、`fr_cycle()` 是这次到达的通信周期号。一个静态槽按周期相位轮流排好几帧，处理器读到的是**实际到达那一帧**。`send(frame_id())` 在这种处理器里是编译错误——把槽号当 CAN id 发出去是两套编号混用最典型的错。
- 节点会收到**自己发出的帧**：通配或同 ID 处理器里无条件发帧会自激成环，用 `frame_id()` 过滤。
- 帧处理器里用 `this` 读触发帧：`this.bus` / `this.id`（CAN）/ `this.slot`、`this.cycle`（FlexRay）/ `this.len` / `this[i]` / `this.signal("名")`；`node.bus` 是脚本自己的 CAN 通道，定时器里也能用。网关脚本因此不用硬编码触发帧的 id 或总线号。
- **发送 FD**：`send` 只在载荷超过 8 字节时自动走 FD；需要 8 字节或更短的 FD 帧用 `send_fd(id, buffer[, brs])`（`buffer` 必须是 `bytes(n)`，`brs=true` 同时切换数据段波特率；`send_fd_ext` 强制扩展帧）。`send` 的逐字节形式仍然最多 8 字节。
- 编译或运行出错即**自动停止运行**，日志留原因；重新 Apply 或重启测量恢复。周期定时器错过的点收敛为一次触发。
- `print(...)` 进节点日志（200 行封顶）并同步进 Write 窗口。
- `examples/` 有一组可运行示例（心跳、延迟应答、按值分发、信号监视、嗅探转发、错误监视、派生信号、系统变量联动、FlexRay 网关）。

## 总线与数据库（Buses 窗口）

- `EV_` 环境变量的 min/max 若写成浮点或 `3.4E+038`，导入时会归一化为整数后再解析，不影响报文/信号。
- 一条总线可加载**多个 DBC**：`Open...` 换主库（也接受只含一个 CAN cluster 的 ARXML），拖放或 `+` 附加扩展库；Buses 顶部可按名称/类型/来源过滤总线，也可把 DBC 或 ARXML/FIBEX 拖到弹窗里。把 DBC/ARXML/FIBEX 直接拖进工作区会打开 Buses 并在顶部保留绑定条：自动指向当前可用总线，可按需改选总线后点 **Bind**（DBC 只绑 CAN，FIBEX 绑 FlexRay/Ethernet，ARXML 扫描后按所选总线类型选 cluster），不用再拖第二次。解码按库序进行，重名报文先到先得。
- **一次导入全部 ARXML cluster**：Buses 顶部的 `Import ARXML...` 扫描文件里的 `CAN-CLUSTER` / `FLEXRAY-CLUSTER` / `ETHERNET-CLUSTER`，每个 cluster 建自己的总线。CAN cluster 读成 CAN 路（标识符/帧类、帧长、帧→PDU、I-Signal、compu/单位、PDU 周期、ECU 端口的发送方），FlexRay/Ethernet 落在各自编号空间的下一个空索引；同一文件与 cluster 再次导入会刷新那一路的数据库，不会重复建路。多个 CAN cluster 可以共享同一份帧/PDU/信号定义，地址以各 cluster 自己的 triggering 为准；triggering 放在 cluster 外时按 `/Cluster/<名>/...` 引用归属。CAN 行的 `Open...` 可换成 DBC 或只含一个 CAN cluster 的 ARXML（会离开当前 ARXML 源）。Container/Multiplexed/Secured PDU 不在此读取范围。
- **比特率是选的不是输的**：仲裁段下拉给 `10/50/100/125/250/500/800/1000` kbit/s，FD 数据段给 `0（无 FD 段）/1000/2000/4000/5000/8000`。选错比特率不会报错，只会把整条总线的帧全部解错。工程里已存的值一定在列表里。
- **DBC 自动重载**：每 2 秒比对校验和，外部修改自动生效（测量停止时同样比对）；库里新增的发送报文会出现为生成器条目，但**不自动发送**。
- 数据库列表随工程保存（相对工程目录）。
- **节点角色**：每个 DBC 节点是 Buses 里的 chip——勾选 = **Simulated**（本工具以它名义发送），取消 = **Offline**（缺省；真实节点的流量经 Real bus 或回放进来）。切换角色不改写生成器条目的开关。
- 通道编号映射在 **Setup → Replay setup 的 Channel map**：把日志里的通道编号指到本工程的哪一路；回放过或存过映射的通道会出现在这里（详见「回放与录制」）。

## 回放块

- 把某节点录制日志里它的报文重新发到仿真总线上，按录制间距发送。在 **Setup → Generator** 底部的 **Replay blocks** 新建与编辑：选日志、可选 DBC 节点、可选 hex id 过滤（如 `100, 3F4x`；后缀 `x` 表示扩展帧，留空 = 全部）。行上的 **Edit** 可改名称、总线、节点、日志和 id 过滤，Save 提交，非法 id 会就地提示。行上的 **Copy** 复制出同名 `… copy` 的停用副本（同一日志、同过滤），改 id 过滤做变体最省。
- **只在仿真模式下生效**：回放模式下整份日志本来就是信号源，块保持静默。
- 载入失败（路径无效、过滤后无帧、节点不在库中）会**停用该块并就地写明原因**。新块默认停用。
- 声明随工程保存，打开工程时坏路径就会暴露。

## 交互式生成器

- **节点是编辑单元**：**Buses** 里把 DBC 节点设为 **Simulated**；**Setup → Generator** 按总线列出各节点的条目（每路有 **All on / All off**）（On / 周期 / FD / BRS / 信号拖拽 / 激励 / 静态物理值）、Add 与回放块，行上标出所属节点。原生 Generator 里通过可搜索的 **Add message… / Add source…** 添加条目与激励，展开 Sources 后可直接给未挂激励的信号填 **Static values**，Enter/失焦即编码进 base payload。BRS 只在 FD 勾选后可用，让数据段跑总线的 FD 数据速率；Trace 的标记显示为 `FD·B`。脚本在 `on stop` 里用 `test("name", condition)` 记录断言，停止后 Scripts 的 Tests 面板与 Write 里给出通过/失败结论。
- **实际发送需要同时满足**：测量运行中、节点角色为模拟、条目 On、周期非 0。角色切换**不改写**条目开关；新建条目默认关。不发送的原因在行上看得见（行上的状态词显示"角色"或"MUTE"）。
- **FlexRay 槽条目**在 **Setup → Generator** 的 FlexRay 区按总线编辑，不另开窗口。下拉只列**描述把这路里哪些帧绑给它发送**的槽；描述没说的槽就没有条目可加（状态行会点明缺的是哪一条：没加载描述 / 没调度这个槽 / 没说这帧由谁发）。本工具不推断归属，所以也没有"手工输入任意槽号"的入口。
- **FlexRay 的周期按通信周期数计，不按毫秒**：静态槽在调度表排给它的那个周期发送，能改的只有"每几个周期"，弹窗实时显示它等于多少 ms。`0 = 事件触发`在 FlexRay 不存在（填 0 会被拒绝，要它不发用 On 勾选框）。这一路没有描述（或没声明周期时间）时退回按 ms 编辑，行上的悬停说明原因。改周期数不是改调度表——槽号、相位、载荷宽度仍归描述文件。
- **载荷宽度归描述**：hex 框接受该槽声明的字节数，填少了补 0、填多了**整笔拒绝**并说明差多少（不静默截断）。
- **FlexRay 发送**：生成器条目、脚本、触发器和 Panel 的帧在 Real bus 且端口可写时经硬件发出，同时保留在本会话；端口只拿到接收权或驱动拒绝时，第一次失败写进 Write，后续帧仍可在本会话观察。单口设备不能把发出的帧收回，真实回环需要第二个 FlexRay 节点/接口。面板标题与行上 chip 不再写“仅接收”。FlexRay 侧没有 DBC 节点，所以也没有角色开关，条目只有 On 与 MUTE 两态。
- 回放时该槽若被日志自己带着，条目整个回放期间不发送（chip 显示 MUTE），退出回放照常。
- 行内 hex 与信号值是**最近一次实际发出的那一帧**；描述被移除后条目照旧存在并发送（行上写明"没有描述，无人解码它"）。
- 信号行：物理值拖拽编辑（被激励接管的只读，改回 Constant 解除）、激励 Ramp / Sine / Step / Random / Triangle / Counter 带参数弹窗；**Sources** 里用可搜索选择器按信号名/单位过滤，选中即添加，已驱动的信号不再列出。

## 硬件联动（Kvaser / Vector）

- **连接**：Buses 里选中总线，在硬件通道下拉里选本机通道再点 **Attach**（前缀 `[K]` / `[V]` 标明驱动），**Detach** 随时可做。挂上后卡片显示用的是哪个端口。
- **Bus mode（Local only / Real bus）是流量是否经硬件发出的唯一开关**。Local only 下硬件连接保留但不收不发（行上标"未启用"）；Real bus 下 RX 进入总线，"模拟"节点的一切发送（生成器、脚本、触发反应帧）经硬件发出。想只听不发，把所有节点角色留在"离线"。
- 统计条的 **Bus mode** 格说明**帧的走向**：`Local only`（未挂载硬件或未启用）、`Real bus · N`（N 个 CAN/FlexRay/Ethernet 端口已连接硬件）、`Local only · N`（已挂载 N 个端口但保持停放），Replay 时是 `Wire-free`。
- **CAN FD**：按总线的 FD 数据段波特率申请 FD 能力；Kvaser 与 Vector 都配置数据段，无匹配预设或硬件不支持时**降级为经典模式**并如实标注（Vector 会带上驱动返回的原因）。
- **USB 重新插拔后的恢复**：程序每秒检查一次 Windows PnP；设备拔出或重新插入时，会自动关闭 Vector 连接、重开 XL 驱动并刷新通道列表，不需要手动点 Refresh，重新插入后的 FD 能力也随之恢复。`Refresh channels` 仍可手动强制重扫。Kvaser 连接不受影响。
- **离线通道**：VN1610 通道按 Windows PnP 的存在性过滤（VID_1248/PID_1050），驱动留下的空名字离线记录也会被清掉；尚未建立型号映射的 Vector 设备仍以驱动配置列表为准。同型号多台设备在通道名重复时会附加 `S/N` 或 `dev N` 以便区分。
- **接收**：连接后适配器收到的一切帧照常进入总线。真实节点就这样进入工具——把它的角色留在"离线"（我们不代替它发送），它的流量照常显示。
- **仅接收降级**：优先申请收发；通道被别的程序占着时自动降级仅接收并标注。物理适配器的仅接收句柄写不进去（帧仍进内部总线，视图不丢）。
- **发送被线路拒绝会留下记录**：第一次写入 Write 窗口并带上驱动给的原因，之后只累计次数，Buses 行标红 `发送被拒 ×N`（悬停读原因）。两种失败走同一句话：驱动当场拒绝写入；以及帧被接受、总线上没有节点应答（后者只出现在事件流里，行里带上驱动回报的 tag 号）。
- **与其他工具共存**：驱动的仲裁是通道级的——本工具连接期间别的程序可能起不了同一通道，反之亦然。换工具先在这边 **Detach**。
- CAN 挂载的驱动与通道随工程保存，打开工程时自动重连（适配器不在时状态行报错，工程其余部分照常打开）；FlexRay 的端口与监听不写工程，每次启动后重新 Attach。需要按环境切换整套硬件时，仍可用 `profiles/<名>.toml` 的 `[[hw]]` 做全量覆盖，再用 `--profile` 启动。
- **FlexRay 监听**：Buses 的 FlexRay 区与 CAN 那张表同形（一路一行，Name / 描述 / 速率 / 硬件 / 移除）。
  - **硬件自检**：VN7640 的 FlexRay 口（ch0）已验证枚举、按 FIBEX/ARXML 配置打开、`xlFrTransmit` 单发被驱动接受，以及 App 内 attach / start / stop；空载口 2 秒 drain 为 0 帧。实际收帧、槽/cycle 和 A/B 通道偏移仍需第二个节点或真实流量后验收。
  - `+ FlexRay` = 挑一份集群描述（FIBEX 2.x/3.x 与 AUTOSAR ARXML 都读，GBK 编码无碍），落在第一个没有描述的路索引上；取消则什么都不加。行集合 = 已描述 ∪ 已监听 ∪ 正在回放的日志里真有其流量；最后那种行会灰字标"日志里有这路流量"，`Open...` 就在它自己那一行。
  - **名字只是给人看的**：行末灰字 `#n` 才是这路的 cluster 索引，`FR0:13`、`fr_sig(0, ..)`、`on fr 0 slot 13`、触发规则存的数字都是它，所以改名不会影响要输入的那个编号。清空它、或重新输入 `FRn`，都等于没有名字。
  - **速率与周期只读**：FlexRay 的位时就是调度表本身，要改得改描述文件。
  - **Detach** 关端口，描述与曲线全留着；行末 `x` **删除这一路**——端口、描述以及引用它槽号的一切（曲线、手动勾选行、发送条目、触发规则、规格判定）一起走，**其他各路的路号不会移动**（索引是身份不是列表位置，把后面的前移会让所有打过的数字在未提示的情况下指向另一条总线）。空出来的号下次 `+ FlexRay` 拿回。
  - FlexRay 的端口号与监听本身不入工程；每路的索引、名字与描述路径入工程。
  - **每路的帧只按该路自己的描述解**：槽号在两个 cluster 之间会重复，所以帧名、解码信号、调度都分 `FR{n}`。描述放错路不报错——名字与物理值都会按另一路的调度解释，看着照常，所以行上印出文件声明的 cluster 名供核对。

## FlexRay 在视图里

- **Trace**：与 CAN / Ethernet 帧按时间交错混排——Bus 列写这一路的名字（未改名即 `FR{n}`），ID 列是 `slot N`，Name 列是该路描述里的帧名。勾 **"FR 信号"** 展开解码后的信号子行（含枚举标签）。
- **Messages** 每 **(路, 槽, 帧)** 一行：计数、周期均值 ± 抖动、末帧载荷、帧名。一个静态槽按周期相位可排多帧，所以按槽统计会让帧名每来一帧变一次；解不出帧的到达自成一"无名"行。行首 `▸` 展开后按描述顺序列出信号子行：**信号名缩进在 Name 列、物理值放在 Cycle 列、单位与枚举标签放在 Data 列**，原始值在悬停提示里；只有展开的行才解码，收起不付代价。信号超过 16 个时展开行里出现过滤框，按名称、枚举标签或单位匹配，Esc 清空；长帧先画 50 行，用 **Show all N signals** / **Show first 50** 切换。CAN 与 Ethernet 报文同样可展开。顶部的总线选择与搜索框按 bus / name / id 收窄当前 Messages；搜索框旁的漏斗使用与 Values/Graphic 相同的高级 filter（AND/OR/NOT，字段 Name / ID / Kind / Data，contains/equals 与否定），条件随工程保存；总线选择与 Trace 共用，切换视图不会丢过滤。垃圾桶图标（Clear）清逐报文计数（二次确认：第一次变成红对勾）；展开/收起图标一次展开或收起所有可解码行，剪贴板图标把当前可见行复制为 TSV，复制结果显示在图标旁。Bus / ID / Name / Cycle 的列宽可拖表头边界调整（表头列边界有竖向分隔线，悬停变蓝；双击分隔线恢复默认宽度；随工程保存）；点表头可按这四列排序（点击时拍快照，新到达的行排在最上面；▲ 升序、▼ 降序、第三次恢复原顺序）。报文行右键可 **Show in Trace**、把整帧解码信号加入 Graphic/Values/State、**Trigger on this message** 或复制行；展开后的信号子行右键可 **Add to chart / Add to Values / Add to State**，只加入该信号。CAN / FlexRay / Ethernet 都走同一入口。
- **E2E**：受保护的 CAN/FlexRay/Ethernet 行显示 `E2E Pn`；当 ARXML/DBC 给出 profile、Data ID 和 CRC 位置时，同时校验 CRC（Profile 1/2/4/5/7/11/22/44，Profile 4/5/7/44 需显式 CRC 位置），失败标红并写 `✗`；没有 CRC 位置时只保留计数连续性与 Data ID。
- **Messages stats**：FR 槽位与 CAN 报文、Ethernet flow 并列（计数、间隔 min/avg/max、占比）。页眉 FilterBar 支持 Label / Bus / Count / Avg cycle / Jitter / Length（数值条件），条件随工程保存；列宽可拖、双击分隔线恢复默认、随工程保存；点表头按该列排序（点击时拍快照，新行仍在最上面）；页宽不够时 Bus（<480px）与 Min/Max（<700px）自动收起，和 Messages 用同一套按槽位宽度的规则。
- **作用域**下拉有 `FlexRay: <路名>` 一档（与 `Bus: CAN{n}` 分列，因为两套编号不互解）：只看这一路，占比也算这一路的。**Manual 手动勾选的集合**同样能勾槽，与 CAN 报文共用同一份勾选集合。
- **信号可订阅**：Graphic / Values / State 都能选 FlexRay 信号，身份就是 `(路, 槽, 信号名)`。
- **录与放对称**：CANoe 录的 BLF 与 ASC 里的 FlexRay 收帧一并读入；本工具自己录的文件也写同类对象/行，录完再放回来是同一批帧。`--convert` 与 Trace 的 ASC 导出保留 FlexRay 流量。
- 负载与规格另有口径，见下面"总线统计与规格监视"。

## 车载以太网

- **数据来源**：PCAP/PCAPNG 与 BLF 的 Ethernet 对象（类型 71/120/121）都可回放；录制时 `.asc`、`.blf` 与 `.pcap` 都会写 Ethernet（ASC 用 CANoe 的 `ETH` 行），PCAP 仍是通用交换格式。
- **实时口**：Buses 选中 ETH 路，在 **Live port…** 里选 Npcap 接口并挂载；RX 帧进入 Trace/Messages stats/触发/录制，Panel/Trigger/脚本发出的 Ethernet 与 SOME/IP 帧走该端口；Bus mode 为 Local only 时端口仍挂着但不收发。Npcap 未安装或没有接口时下拉为空，错误写在行内。
- **矩阵**：Buses 加载 AUTOSAR Ethernet 矩阵（ARXML）或 FIBEX（Vector 导出的 FIBEX 扩展名通常是 `.xml`，不是 `.fibex`）的 CHANNEL/FRAME/PDU/SIGNAL；没有 frame 的 PDU-only ARXML 也会保留 PDU triggerings 与 socket/endpoint，显示 cluster/VLAN、PDU、endpoint 清单（含 endpoint→PDU 关联），并明确提示帧解码不可用。收到匹配 endpoint 的 UDP NM 帧时，PDU 信号解码后按变化写入 Write（重复值不刷屏），并按 RepeatMessageRequest / sleep-ready 信号给出 RepeatMessage / NormalOperation / ReadySleep / PrepareBusSleep / BusSleep 状态（3s/5s 超时）。官方 XSD 校验可运行 `pwsh scripts/validate-arxml.ps1 <arxml>`（默认用 `target/refs/AUTOSAR_00052.xsd` + `xml.xsd`，该 schema 是 R23-11，不是 4.2.2）。捕获 flow 按 VLAN、payload 长度和 IEEE1722 EtherType 打分匹配；多个候选或无候选都不猜，Name 列退回 MAC 对。`FRAME-LENGTH 含 L2 头` 是项目开关（随工程保存）：打开时按「声明长度 − 14」与捕获 payload 比较。
- **解码**：`I-SIGNAL-I-PDU` 里的 I-Signal 位偏移、大小、字节序、符号、factor/offset、单位和值表；同一 I-SIGNAL 被多个 PDU 复用时，按每个 PDU mapping 的 `START-POSITION` / 字节序分别解码，不丢第二个 PDU。Container / Multiplexed / Secured PDU 不在当前范围内。
- **Trace**：以太网帧与 CAN/FlexRay 按时间混排。Bus 列 `ETHn`，ID 列 EtherType，Name 列矩阵帧名（无唯一匹配时是 MAC 对）；右键可把该 L2 flow 加入本窗口的 Manual 选择。作用域多一档 `Ethernet: ETHn`。
- **实时 vs 会话**：没有挂实时口时，Panel 的 **Send message** 只注入本会话并进入当前录制；挂了实时口且 Bus mode 为 Real bus 时，帧走线上，Trace 里由 Npcap 回读。
- **Messages stats**：每个 L2 flow 一行，MAC、VLAN、EtherType、计数与周期；CSV 导出同样包含。
- **订阅**：以太网信号进 Graphic / Values / State，身份是 `(ETH 路, 帧名, 信号名)`，随工程保存；作用域为某个 Ethernet 路或 Manual flow 时 Messages stats 也按同一规则收窄。
- **Channel map**：抓包工具的以太网 channel 有单独一张表，先映射到工程的 `ETHn` 再匹配矩阵、解码和聚合。
- **导出**：Trace 窗口的下载图标（Export）按扩展名选格式——`.asc` 写 CAN/FlexRay；`.pcap` 写经典 PCAP（LINKTYPE_ETHERNET，保留 MAC、VLAN TPID（含 0x88A8）、EtherType 和载荷，不写 FCS；经典 PCAP 没有方向位，Rx/Tx 都按线上帧导出）。Messages stats 的 CSV 里以太网行把 EtherType 放在 `id` 列、VLAN 写进 `name` 列。

## 触发器（Triggers 窗口）

- **条件**：信号越阈（沿触发）、ID 出现、错误帧、周期超时、FlexRay 帧到达（按路 + 槽）、FlexRay 信号越阈、FlexRay 槽超时、系统变量越阈、CAN 载荷字节匹配（未描述帧：字节/掩码/期望值）、CAN 消息 E2E 计数器 gap/jump、以太网 flow 出现（路 + EtherType + 可选 VLAN）、SOME/IP service 消息（路 + service，可选 method 与 message type；留空为任意）。CAN 与 FlexRay 的条件形状一致。
- **CAN 信号条件**：帧与信号合成一个可搜索列表，按帧名、ID、信号名、单位或注释过滤，组头下只列该帧的信号；方向键选择、Enter 确认，选中后 ID 与信号一起填入。
- **动作**：开始 / 停止录制（**Recorder** 选 All recorders 或某个模块）、发送整条消息（CAN / FlexRay / Ethernet / SOME/IP；CAN 反应帧可镜像触发帧的同名信号；Ethernet 用矩阵帧名 + hex 载荷，VLAN/EtherType/长度取自矩阵；SOME/IP 填 service/method/client/session/type，并可选 UDP/TCP 与 TCP host/port；session 填 0 表示自动递增；并可按 ARXML 字段名填 `name=value`（留空则用 hex payload））、插入标记、清空 Trace，以及写系统变量、跑脚本动作（`on panel_action`，可带值）。写单个信号不再作为动作：要临时改一个值，用系统变量做中间量，再由脚本/Setpoint 落到信号。
- **添加与工具**：顶部 **Add rule** 按 CAN / FlexRay / Ethernet / Global 分组列出条件类型；**More** 收纳 Check、Re-arm latched、Export、Import。录制默认值折叠在 **Recording limits** 里，规则行只保留开关、Copy、Edit、单条 Re-arm 和删除；**Copy** 把条件/动作/冷却/上限整条克隆成新规则（默认停用、计数清零），做阈值变体只改一个数。
- **每条规则自己的节流与录制上下文**：**Cooldown ms** 限制两次触发的最小间隔，**Max fires** 到数后不再触发（0 = 不限）；**Pre frames / Post frames** 留空继承全局，填写后只影响这条规则启动/停止的录制；行上的 **Re-arm** 只复位这一条的锁存与计数，表头的 **Re-arm latched** 仍管全部。
- **触发可见、可跳**：每次执行动作都会在 Write 里留一行（规则、条件、动作、结果），并进入回放条的 **←/→**（Prev / Next trigger，悬停有名称）；**Insert marker** 仍额外在曲线画琥珀色虚线。动作失败（缺发生器条目、未知变量、未测量等）标成 Warning，不会静默。
- **就地建规则**：Trace 行右键 **Trigger on this frame**、曲线 lane 右键 **Trigger on this signal**，用当前地址/信号预填一条新规则，再在 Triggers 里改阈值与动作。CAN / FlexRay / Ethernet flow 与 SOME/IP 帧都可以就地建；`sig:eth:`、`derived:`、`sysvar:` 信号分别落到 EthFlow / Derived / SysVar 条件。
- **触发启动的录制**自动带预触发上下文（默认事件前 256 帧）；**触发停止的录制**再滚 32 帧才闭文件，只关闭动作指定的 Recorder。手动录制用 Pages → Measurement Setup 里对应 Recorder 行的 **Start / Stop**，立即开始/停止。顶部可调预触发 / post / 标记上限，随工程保存。
- **锁存**：ID 出现 / 错误帧 / FlexRay 帧到达这类"出现"条件每次运行只锁一次。**Re-arm latched** 手动重置；**清空 Trace** 的动作也会顺带重置所有出现类锁存。信号越阈与周期超时的电平不受影响。
- 触发器随工程保存；运行态电平与计数不写入文件。
- **导出 / 导入**：Triggers 窗口的 **Export** 把当前全部规则写成 `.rxtriggers`（JSON，带版本）；**Import** 追加到当前工程，按 cluster 名称重新映射总线，逐条校验；解析失败和跳过原因留在 Triggers 窗口里，重试或关闭前都能看到。引用不存在或重名的总线不会被静默猜一个。
- **Check**：静态检查规则引用的总线、sysvar、派生通道、发生器条目、脚本动作和目标帧是否存在；导入后或开跑前用它找出“武装但不会触发/动作可能失败”的规则。它不重放流量，运行时仍以 Write 的 Warning 为准。

## Graphic（曲线页）

- **游标 A/B**（曲线区的旗标图标）：点一下在可见数据中点放一条游标（依次标 A、B、C…，Δt 取 A/B 两条），按住游标线拖动微调，垃圾桶图标（Clear）二次确认后清掉全部。在游标线上右键打开游标菜单，可把该时刻居中、只删这一条或清空全部；菜单标题显示游标字母与精确时刻。右上角读数给 `A`/`B` 两个时刻与 **Δt**（自动换单位，B 在 A 前就读负数），下面每个 **Plot** 或 **Read** 信号一行 `名字 A值 → B值 Δ差值`。
- **Read 信号**：Signals 选择器里每个信号都有 **Plot / Read** 两段式模式开关。Read 只订阅、不画 lane，但读数表始终存在：没有游标时显示 **Live values** 与最新值（列头 `Now`），有游标时切到游标值，A/B 时一起显示 A/B/Δ 与区间统计。点当前模式可取消，切换另一段直接换模式，Ctrl-click 信号名也能切换 Read。图上一个 lane 都没有时仍可拖游标读数，Read 集合随工程 workspace 保存。
- **大库选择**：选择器默认按报文收起，只先列出 bus / frame；点报文头展开信号，搜索时自动展开命中的报文。展开后的帧头有 **All / None**，按当前可见信号批量加入或移除；曲线选择器一次加入超过 8 条时先确认，避免误开一屏 lane。顶部 **Selected** 区汇总已选信号和只读信号，点一下可移除，**Selected only** 只显示当前已选/已读项。DBC Explorer 同样默认收起报文，并提供 **In use only** 过滤已加入曲线或 Values 的信号。
- **Maximize 读数**：Graphic 页最大化时读数表变成左侧竖栏，信号名与 A/B/Δ 值同行紧挨，图表占右侧；未最大化仍保留图下方的读数表。
- 游标记的是**时间**：平移、缩放、实时推进都让线跟着视图走，标的点不动；跑出视野的游标不画线，时刻仍留在读数里。没打上的那条印 `-`，没有样本的时刻也印 `-`——不把 0 当成一个读数显示。横轴刻度是**测量绝对时间**（秒），右端是最新可见时刻，不再以右端为 0 显示相对负时间；缩放时小数位自动调整，最窄 100 ms 窗口也能分开相邻刻度。
- **Fit 全跨度**（页眉四角图标）：把时间窗设为当前已绘制数据的最早到最晚跨度，并回到 LIVE；覆盖整个测量，实际能保留多久取决于历史内存预算（约 1 GB）。滚轮缩放上限 30 天，最窄窗口 100 ms。
- **长时间 / 100 Hz**：历史按整个测量保留，不再固定 1 小时或按点数截断；超过约 1 GB 总预算时只丢最旧的采样。核心按 10 ms（100 Hz）采样；显示端所有曲线共享约 100 万点预算，单信号最多约 72k 点（选中的信号多时自动分摊），用 min/max 抽稀保留首尾和尖峰。**放大/平移时按可见时间范围从核心历史重新取 min/max 点**，所以抽稀掉的 100 Hz 细节会回来，不只是在浏览器里拉伸旧点。首次打开超长录制、首屏缓存超过约 200 万点时，抽稀在工作线程里准备，回放和核心命令不会被它阻塞。**Setup → History memory** 可把共享历史预算设为 64 MB–64 GB（默认 1 GB，按浏览器保存）；调高后当前运行可继续保留更多采样，调低会立即丢弃最旧采样。
- **导出图片**（页眉相机图标）：把当前图表区按原分辨率存成 PNG——曲线、lane 名、游标与 Δt 读数、LIVE/HOLD 标记都在图里，写报告或提报障单直接贴；文件名带时间戳。
- **过滤**：页眉 FilterBar 按 Signal / Label / Bus / Frame / PDU / Unit 过滤当前曲线 lane 和 Read 读数；只影响显示，不取消订阅。条件随工程保存，命名 filter 复用 Signal 族。
- 曲线 A/B 游标位置与 Read 集合保存在 Web workspace 里，随工程保存恢复。

## 派生信号（Computed）

- 信号选择器里的 **New derived signal…** 新建一条虚拟通道；表达式用 `[Bus:Frame:Signal]`（帧名或 id）引用数据库信号，用 `[derived:Name]` 引用另一条派生通道。选择器会把完整路径插进表达式，避免重名歧义。
- 支持 `+ - * /`、比较运算，以及 `abs` / `sqrt` / `min` / `max` / `clamp` / `round` / `floor` / `ceil` / `sign` / `pow` / `log` / `log10` / `exp` / `mod` / `atan2`。缺失样本、除零、负数开方、非有限结果都会丢点，不会填 0。
- 窗口函数 `moving_avg` / `moving_min` / `moving_max` / `moving_rms` / `integral` / `slope` 的第二个参数是**秒**，例如 `moving_avg([CAN1:EngineStatus:EngineSpeed], 0.5)`。它们只接受一个直接的 `[signal]` 引用，按该信号在窗口内的采样计算：平均/最小/最大/RMS、梯形积分、最小二乘斜率。`integral([signal])` 不带窗口时是从第一个样本开始的累计积分；`lowpass([signal], τ)` 是一阶低通，τ 为秒。
- 每条派生信号有名称、单位、Bands，随工程保存；结果以 `derived:<id>` 参与 Graphic / Values / State，也能作触发器条件或 Panel 的 Source。脚本 `emit_value("名", 表达式)` 发布的是同一条通道。
- 一条派生信号最多使用一个 `integral([signal])` 或 `lowpass()`；需要串联时再建一条派生信号。窗口越大、源采样越密，回填越慢，先只订阅需要观察的派生通道。
- **Recompute** 按当前已加载的源历史重建全部派生通道，累计积分/低通从头重算并替换旧曲线；它不会主动扫描一份尚未回放的录制文件。需要从文件离线计算时，仍需先把记录回放到 Fast 或等源历史加载完。

## Panel（操作页）

- 顶栏的 **Standard / 页名** 就是模式与页面切换：Standard 一项，后面每个 Panel 页各一项（一页是 `Standard | Overview`，两页就是 `Standard | Overview | Page 2`，共三个标签）。点击页名进入 Panel 并切到该页；键盘 ←/→ 切换（Home/End 到首尾）。页签放不下时出现左右箭头，自动跟随当前页滚动。画布上方不再另放页签。顶栏页名后的 **+** 新建一页并直接进入编辑。右键顶栏的 Panel 页名，或聚焦页名后按 **Shift+F10**，打开页面菜单（Rename page / Duplicate page / Move To / Import page… / Export page / Delete page；至少保留一页），菜单内 ↑/↓/Home/End 移动焦点；**Move To** 里按“第几个”把页重排；重命名在页签里就地输入。**含控件的页删除要再点一次确认**（空页直接删），避免误删后撤销不回来。每页有自己的画幅尺寸和控件，切换页面会清空选区、撤销历史和剪贴板，但保留 Edit 模式。
- 顶栏 **Standard / 页名** 进入操作页：固定画布默认 **1280×720**，始终显示 **8px 网格线**；画幅 W×H 在未选中控件时显示于右侧 Panel 属性，按 8px 取整，缩小到会把控件挤出画布时会拒绝；窗口不够大时画布出现滚动条，不缩放、不重排。控件尺寸变化时按钮/数值的字号与内边距按控件大小自适应，长标签省略显示，不需要手工调字号。
- 顶栏 **Edit / Done**（Panel 模式下占用 Standard 里 Layout 的位置）进入/退出编辑：右侧 **Properties** 栏常驻（栏头显示当前控件类型或 Panel），点控件显示控件属性，点空白显示 **Panel** 属性（画幅 W×H 与控件数），切换选区时画布宽度不变。**+ Add** 菜单添加 Button / Value / Bar / Gauge / Lamp / Toggle / Setpoint，拖动控件移动、拖右下角缩放，位置和尺寸实时吸附网格；最小尺寸按类型，重叠允许落点，但画布顶部会警告并把重叠控件标红，移动或缩放不因重叠被阻止。编辑时控件不触发动作。Panel 页面属于工程：打开或新建工程会整体替换当前页面书，空工程从一张空白 Overview 开始；页面只随工程文件保存，不再复用上一个工程的本地页面。
- 选中控件后右侧属性栏按类型编辑：**Button** 的 **On click** 二选一、互斥——**Send message**（一次发一条 CAN / FlexRay / Ethernet / SOME/IP 报文；CAN 可填 raw 或目录报文，目录报文与 FR/ETH 已知帧可按物理值编码；FR 有可写端口时经硬件发出，否则注入本会话，ETH/SOME/IP 有实时口时从端口发出，否则只注入本会话；SOME/IP 按 service/method 列出 ARXML 字段，数字/字符串/枚举分别输入，没有描述时退回 `name=value`，union 用 `name.$selector`）或 **Script action**（动作名 + 可选数值参数）；**Value** 填 Source（信号 key、`derived:Name` 或 `sysvar:ns::name`）与小数位，只读显示实时值；**Bar / Gauge** 填 Source、最小值/最大值与小数位，按比例填充并同样可用 **Bands**；**Lamp** 填 Source、点亮阈值（Lit at or above）与点亮颜色，源值达到阈值时亮起；**Toggle** 填系统变量名，显示 ON/OFF 并写 1/0（选中的 Bands 有文字/颜色时显示对应值）。**Setpoint** 先选 Target（SysVar 或信号），再填目标、小数位与步进（Step），输入后按 Enter/失焦写入，按对应后端的量程夹取，并可带值触发同名脚本动作。**Bands** 在所有只读控件上一致：每段设置 `<` / `≤` 上限，并为该段从 Values 同一套调色板选颜色；值落在哪一段就用该段颜色和文字，只改数字/填充颜色、不改卡片底色。Lamp 的点亮颜色也从同一调色板选，不再使用 OK / Warning / Critical 这类语义色名。属性栏里的 **Duplicate** 与 **Delete** 复制/删除控件。
- 页面文件：右键顶栏页名 → **Export page** 把当前页下载成 `.rxpanel`（带格式与版本，不含控件 id），右键顶栏页名 → **Import page…** 在浏览器里读取文件并作为新页面追加（名称自动去重）。导入严格校验画幅、控件类型与最小尺寸；重叠允许导入，进入编辑后会标红并显示警告。任何一项校验不合格都会在页签下方保留原因且不改动现有页面，直到下一次成功导入或手动关闭提示。
- 编辑快捷键：**Ctrl+C / Ctrl+V** 复制粘贴（自动找空位并选中副本），**Ctrl+Z** 撤销、**Ctrl+Shift+Z** 或 **Ctrl+Y** 重做（工具条右侧是 ↶ / ↷ 图标按钮），**Delete** 删除选中控件。不做手动微调与对齐工具，位置和尺寸都吸附网格。
- 控件会表达可用性：未测量时写信号/发报文的按钮禁用，写信号的 Setpoint 也要求测量在跑；脚本动作只在有运行中的同名处理器时可用；未知总线/帧、未知 SysVar 或未绑定的控件显示占位并提示原因。
- **Fullscreen** 让 Panel 盖住顶栏和状态栏，但仍保持浏览器窗口；画布按当前尺寸居中，不缩放。`Exit` 或 Esc 返回；编辑时 Esc 先清选中/退出编辑。
- 画布尺寸、控件坐标（按格）与绑定以 `.rxpanel` 文档存进工程文件；打开工程时自动合并回 Panel，不需要手工 Import。View 模式下按钮直接执行所选 **On click**。

## State Tracker

- 对订阅信号的历史做状态分段：值不变的最长区段为一条带，带内标值。
- **右键一行 → Remove** 删除状态行；行内 **bands** 编辑分段。
- 页眉 FilterBar 按 Signal / Bus / Frame 等条件过滤状态带；只影响显示，不取消订阅；条件随工程保存，命名 filter 复用 Signal 族。
- Graphic 的 lane 菜单或 Values 里**右键任一信号**即可加入 State Tracker。
- 恒定贴实时边缘（回放中跟随播放头）；时间窗 5 秒到 30 分钟预设；**Min ms** 把更短的区段并入前一段（0 = 全部显示）。
- 默认模式取 VAL_ 值表标签（显示枚举名而非数字）；每个状态可固定颜色，未固定的按会话槽位自动配色。自定义模式用 `<` / `≤` 区段，每段自定义名字与颜色。
- 可见状态只有 {0,1} 时自动画成二进制方波。
- **Export CSV** 导出当前窗口的区段表（总线、信号、起止秒、时长、标签），与屏幕所画一致。

## Values

- **Values 页**（可从任意页眉菜单放到任意槽位）：同一份订阅列表，每个信号一行，统一使用行布局。选择器与 Graphic 同一棵树（数据库信号 / 派生信号 / 系统变量通吃）。
- **每行固定显示**：标签 + 值/单位、raw、min/max 与可选 Bar；没有勾选框，也不再计算 avg。页眉 **1 col / 2 col** 切换单列或双列排列。Bar 只有显示/不显示；显示时若该行应用了 BandSet 就用区段颜色，否则按声明量程（缺失时用观察范围）填充；枚举或无范围信号不显示 Bar。
- 页眉搜索框按信号名、帧、PDU、总线或单位过滤（F2 聚焦、Esc 清空），过滤时显示匹配数；旁边的漏斗打开高级 filter：AND/OR 组、NOT，条件可按 Signal / Label / Bus / Frame / PDU / Unit 做 contains、equals 或否定；空条件忽略，和搜索框同时生效，条件随工程保存。
- **右键一行**：Show bar（开/关）、Settings…（小数位与 BandSet）、Move up / Move down、Remove。行可获得键盘焦点：Menu 键或 Shift+F10 打开同一菜单，Alt+↑/↓ 直接上移/下移一行。
- **Input filter / 断开**：在 **Layout → Pages…** 的 Values/State/Graphic/Trace/Messages 详情里选命名 Filter；Values/State 只显示匹配行，Graphic 只保留匹配的曲线/读数，Trace/Messages 只显示匹配帧/报文。Filter 断开或页面 **Disconnect** 时页面显示 Disconnected 占位。Filter 文本和分配随 workspace 保存。
- 整行可拖动排序（拖到目标行上半/下半），也可用右键菜单 Move up / Move down 或 Alt+↑/↓；过滤生效时拖动与菜单移动都停用以免错位。行序、单/双列、Bar、标签、小数位与 BandSet 都随工程保存。垃圾桶图标（Clear）二次确认清空。

## 过滤器

- Trace / Messages / Values 页眉搜索框旁的 **漏斗** 共用同一套 filter：AND / OR 组、NOT、最多三层嵌套；空条件忽略，搜索框和高级 filter 叠加。
- 字段按面板族区分：Signal 族（Signal/Label/Bus/Frame/PDU/Unit；Values、Graphic、State）、Message 族（Name/ID/Kind/Data；Messages）、Message stats 族（Label/Bus/Count/Avg cycle/Jitter/Length）、Trace 族（Direction/Name/ID/Data/Kind/Decoded/Time）。操作符为 contains / does not contain / equals / is not；数值字段（如 Trace 的 Time）另有 `=`、`≥`、`≤`、`>`、`<`。
- **Saved filters**：弹层顶部的下拉列出同族已保存 filter，选中即载入草稿；**Save as…** 起名保存，选中后 **Save** 更新，**Delete** 删除。命名 filter 只作为模板，载入后仍需 **Apply** 才作用到当前面板。
- 各面板当前高级 filter 与命名 filter 库都随工程保存，并在 `localStorage` 留一份；快速搜索框仍是会话状态。

## 系统变量

- **Setup → Variables**：CANoe 式命名空间变量。表里列 namespace、name、实时值（行内可改）、Init、Min、Max、单位/备注。定义随工程保存。
- **Bands**：工程可维护多套命名 BandSet，变量和控件通过 id 引用，每段是一个 `<` 或 `≤` 的上限，最后一段无上限；每段可选 `text`、`color` 或两者都有。例如 `Status` 给“正常 / 部件出错”，`Color` 只给调色板颜色。Variables 的 **Band sets** 页统一增删改，并可按名称/id 过滤；所有选择 BandSet 的下拉也支持输入过滤，系统变量默认、Values、State 和 Panel 属性栏共用同一个选择器。Panel 的 Value / Toggle / Setpoint / Bar / Gauge / Lamp 在属性栏 **Bands** 里选一套；**Default** 跟随变量的默认 BandSet，**No bands (override)** 显式关掉区段，变量没有默认 BandSet 时只保留一个 **No bands**。文字缺失时先回退 DBC `VAL_` 标签，再回退数字；颜色缺失时回退默认色；脚本、触发器、曲线和统计继续使用数值。旧 Values/Monitor 的 cut/color 会转成区段；旧的 `legacy:*` BandSet 引用会清空，打开后请在 Band sets 中重新选择；系统变量的旧内联 labels/bands 不再迁移。
- 脚本用 `sys_get("ns::name")` / `sys_set("ns::name", v)` 读写系统变量；信号用 `报文名.信号名`（非标识符名字用 `报文名["信号 名"]`）读取。写入被夹在界限内；引用未定义的变量/报文/信号在节点启动时报出来。
- 每个变量发布为一条可观测流，信号树里按 namespace 分组。
- 每次开始测量所有变量回到声明的初值。值为数值型；改名 = 删旧 + 建新，脚本引用不会自动跟随。

## Write 窗口

- **Write 页**：整系统一条滚动输出——节点 `print`（带归属）、装配检查 `[check]`/`[info]`、告警、节点停止的错误（红）、命令消息（蓝）。浏览器端保留最近 500 行并虚拟滚动，只有视口附近的行走 DOM。
- 每行带墙钟时间戳；停在底部时自动跟随新行，向上滚动阅读时不被拽回。顶部按类别过滤。**导出**写当前过滤视图（与屏幕同形）；全被滤掉时拒绝导出而不写空文件。
- **状态栏只留最后一条，这里才是记录**：步进中出现的新消息（回放到达末尾、触发命中、post-roll 结束）与后端的执行失败（工程读不到、导出失败、描述装载失败、面板写值被拒）都同步写入 Write。前端在发命令前就能拦下的失败（文件选择、导入校验、没有可复制信号等）则留在顶栏下的错误条或弹窗/面板内。
- **命令失败也留痕**：导出没给路径、保存缺工程路径、脚本写盘失败、未知命令类别……凡是会在状态栏报一条的执行失败，同样以红色整句写入 Write——状态栏被下一条消息刷掉后，这里仍能查到"刚才为什么失败"；顶栏错误条的 **Open Write** 按钮直接打开 Write。
- 打开缺文件的项目时，状态栏只说"loaded · N 项未能载入（Write 窗口有明细）"，逐条原因（红色）在 Write 里——能恢复的部分照常恢复。

## 总线统计与规格监视（口径）

- **Busload** 按线上一帧占时算：经典帧 `47+8·len` 位、扩展帧 `67+8·len` 位、FD 的载荷与 CRC 走数据段速率（位数为无填充近似）。1 秒滚动窗，**窗口只由新帧推进**——总线静默时读数冻结，不归零。错误帧单独计数并计入占时。
- **FlexRay 的静态段占用**单位是槽不是长度：一帧占用的介质时间 = 该路描述的 `静态槽长 × 宏 tick`（载荷 24 字节还是 254 字节都一样）。两点边界：动态段不计入；没有加载描述或没声明槽时长时**只数帧、不报占用率**（显示 `-`，而不是无依据的 0 %）。
- **垃圾桶图标（Clear）**（Messages stats）清的是逐报文计数，CAN、FlexRay 与 Ethernet 一起清；测量照常，负载与规格记忆不受影响，过滤器不重置。
- **规格监视**用逐步区间判定周期（不是运行平均，也不受单帧毛刺影响）。四类判定：**Unknown**（库里没这个 ID / 这路描述排不出这一帧）、**Dlc**（长度不符）、**Cycle**（周期漂移超容差）、**Missing**（静默超过宽限）。同一报文持续违规只加深计数，不重复开行；Export 的 CSV 头部带判定前提。
- **FlexRay 走同一套判据，前提换成调度表**：Unknown = 到达的槽/相位在这路描述里排不出帧；Dlc = 实到载荷**短于**声明长度（长于不算，槽载荷定长，帧名之外的填充不是错）；Cycle = 实测间隔偏离"**周期重复数 × 这一路的通信周期**"（那个 ms 数就在 Buses 行上）超容差；Missing = 原本在到的帧静默超过宽限。
- 扩展帧在表与 CSV 的 id 列带 `ext` 后缀。

## 回放与录制

- **打开录制的统一语义**：**R → Open recording…**、空工作区的 **Open recording…**、**Run mode → Choose recording…** 与直接把 ASC/BLF/PCAP/PCAPNG 拖进窗口，都会上传/选定文件、切到 Replay 并立即开始播放（底层 `open_log play:true`）。核心的 `recentLogs` 会出现在 **R** 菜单的 **Recent recordings** 和空工作区的 **Recent recordings** 里，点一下同样直接打开并播放；**Setup → Replay setup** 的录制列表也汇总这些最近日志，是换当前 Replay 源的位置：勾选 Active 只装载并停在起点（`open_log play:false`），点 ▶ 或 Play for/Go 才开始。
- 回放按时间戳顺序调度，**不提供进度条随机跳转**（CANoe 的录制模式同样如此）：进度条只跟随不回跳，要向后赶用 **Fast**（一次读完剩余日志；有 **Play for / To** 目标时停在目标）。倍速用 **Speed** 下拉直选（0.5x / 1x / 2x / 4x / Fast）；暂停/恢复的边沿不产生重复帧。
- **时间按容器原样显示**：ASC 从 `0.000000` 起算，录制起点晚于测量起点时，前面那段静默也照走；不归一化、不裁剪。分析结果里的时长也是日志末尾的绝对时间。Fast 是独立模式，仍受 **Play for / To** 的目标约束，分批读取后继续，不会只交一批就停。
- **数据优先**：读取和统计跟不上时，回放会按已交付的数据降速，而不是把时间推到未处理的数据前面；因此高倍速下的实际速度可能低于选项，但不会跳帧或伪造时间。宿主按下一事件或停止目标的截止时间休眠，空闲或暂停时阻塞等待命令，不做固定节拍轮询。大文件的 Fast 也按批推进：Trace 环满后按批回收，回收的帧只留在内存归档（上限 100 万帧），不会因为回放去写临时文件。Fast 期间宿主读满一批就让出、不等发布节拍，Trace 窗口约 4 Hz 刷新，停止或暂停后立即补到最新。
- **SOME/IP**：回放 PCAP/PCAPNG 或 BLF 时，IPv4/IPv6 的 SOME/IP 消息会解码到 **SOME/IP** 页，分 **Events / Services / Availability / Database**：Database 是不需要流量的 ARXML 视图，可按 service/instance/eventgroup/endpoint 过滤，instance 显示 endpoint，并在下方列出远端订阅者；Events 默认只列时间、service、method、type 和字段摘要，点一行展开 L4/方向、client/session、return、endpoint、SD 与完整 payload，不靠横向滚动；Services 按 service 汇总消息数、method 列表、类型、SD offer 给出的 endpoint、平均周期、抖动和时间跨度；Availability 按 service/instance 给出 Offered / Stopped / Expired、TTL、endpoint 与订阅数（按抓包最后一帧判断 TTL 过期）。UDP 要求长度字段与 datagram 严格一致；TCP 按方向做顺序重组；IPv4/IPv6 分片按 offset/more 重组；IPv6 的 Hop-by-Hop / Routing / Destination / Fragment / AH 扩展头会逐跳跳过。Service Discovery 解析 entry 类型、service/instance、版本、TTL、IPv4/IPv6 endpoint、eventgroup 与 configuration option（按 SD 头里的 entry/option 长度读取，不猜布局）。SOME/IP-TP 按 offset / more-segments 重组为一条消息；ARXML 固定/动态数组（发送可写 `name.$count`）、record、FIELD notifier、service instance/eventgroup、application→implementation 映射、TEXTTABLE 枚举、string/union 已能展开，string/union/struct/array 的长度字段与 alignment 由 SOMEIP-TRANSFORMATION-PROPS 驱动。ARXML 解出的 SOME/IP 字段会以 `SOMEIP 0x1234/0x8001` 这样的合成 Ethernet 帧出现在 Signals 选择器里，record/array 展开为 `Details.Speed`、`Wheel[0]` 等叶子，枚举保留数值供曲线使用，单位与量程从 `UNIT-REF`/`DATA-CONSTR` 读取，可像普通信号一样 Plot/Read、进 Values/State。Events 详情可复制 payload；缺 ARXML、方法/事件未定义或 payload 短于布局时会就地显示原因。本地 Offer 收到 `type=0x00` method 请求时，按 ARXML output 字段自动回 `0x80` 响应（字段填 0）。Panel/Trigger 以 `type=0x00` 发请求、`session=0` 自动编号时，核心会把同 service/method/client/session 的 `0x80` 响应记到 Write；5 秒内没有响应会写超时告警。
- **以太网抓包回放**：`.pcap`、`.pcapng` 与 BLF Ethernet 对象可直接作为回放源（经典 PCAP / PCAPNG / BLF 类型 71/120/121）。抓包的绝对时间戳会重基到第一帧，帧进入 Trace/Messages stats 并参与解码；PCAPNG 多接口按接口编号作为文件里的 ETH 路号，可由 Channel map 指到本工程的路。非 Ethernet 链路类型的包会被跳过，不阻止整个文件打开。
- **前向导航**：回放条的 **Play for** 选 10 ms–60 s，按钮显示 `Play N s` / `Play N ms`，从当前位置播放该时长后自动暂停；**To** 输入绝对日志时间（秒）并 **Go**，播放到该时刻后暂停。停止状态点这两个按钮会先自动 Start 再执行目标，不必先手动点 ▶。两种都走正常回放步进，统计/观察器与连续播放一致；目标在播放头之前会被拒绝（向前有效）。停止位置夹在目标时刻，读取器只交付目标之前的帧，宿主在目标截止时间醒来后停止，不会因固定节拍多走一段。
- **别人的日志靠编号对上**：日志里每条帧只带一个通道**编号**，那是录它的那个人工程里的编号，文件里没有总线名可对照。**Setup → Replay setup** 里的 **Channel map** 列出当前录制里有哪几路、各带多少条（CAN、FlexRay、以太网各一组）；**Analyze 完成后立即用分析结果填好这些行**，不必先播放一遍再过，每行下拉指到本工程的某一路，或选 **No replay**。**As-is** 表示"文件里的编号就当本工程的路号"，表里不留条目；编号在工程里落不到任何一路时，行上直接写 **not replayed**。改动立即生效（已经进 Trace 的帧不动），随工程保存。回放条上的 **Channels** 按钮打开同一张表，有帧被丢掉时直接标出来。
- 编号在本工程对不上任何一路的 CAN 通道不会冒充第 n 路：它先被挡在门外，状态行说一句（每个通道只说一次，同时进 Write 窗口），Channel map 把它的条数照列，等你指过去。FlexRay 一侧不同——没有描述的 cluster 号也照常进 Trace，Buses 的行上标"日志里有这路流量"。
- **分析录制是手动的**：在 **Setup → Replay setup** 选中录制后点 **Analyze**。完成后状态行显示录制末尾时间、总帧数，以及 CAN / FlexRay / Ethernet 各几路；分析在后台进行，不自动启动，也不影响回放；Analyze 按钮上的 **Analyzing… 37%** 按文件字节读取进度更新，停止状态下也会实时刷新。ASC 的分析走轻量行扫描：只取每行的通道、ID 和文件末尾时间，不构建完整帧、不解析 payload，所以长日志也能快速出通道数、ID 集合和总时长。
- 回放默认只播放日志，不运行发生器。需要注入时在 **Setup → Replay setup** 勾选 **Run generators during replay**：注入仍落在日志时基上（日志静默段随之冻结），与日志重叠的条目保持静音。日志 ID 索引由 **Analyze** 生成，并按路径/大小/修改时间缓存；未分析就启用发生器时，Start 会在后台补扫，完成前发生器暂停。回放期间不录制，注入帧不写入文件。
- **录制后端随扩展名**：`.asc` 写 Vector ASC v8 文本（CAN / CAN FD / FlexRay / Ethernet；Ethernet 用 CANoe 的 `ETH <ch> <dir> <len>:<L2 hex>` 行），`.blf` 写 Vector 二进制容器（经典 / FD / 远程 / 错误帧、FlexRay 收帧与 Ethernet 类型 71 都在主文件里）；有以太网帧时才生成 `.eth.pcap` sidecar（纯 CAN/FlexRay 不留空文件，sidecar 给 Wireshark/回放）。`.pcap` 只写 Ethernet PCAP。
- **边录边写**：ASC/BLF 与以太网 PCAP 都在录制过程中增长，不用等停止；进程被中止也不会把整段丢掉。以太网 sidecar 与主文件同目录，可直接作为回放源加入 Replay。
- **多 Recorder 模块**：**Layout → Pages… → Measurement Setup** 里的 Recorder 全部独立；每个有自己的名称、文件、**Input filter** 和 Start/Stop，可并行运行，例如 `CAN1:100` 一份、`CAN2:200` 一份、`FR0:13` 一份。没有主 Recorder；状态条的 **Record** 只是汇总状态（`Off / Armed / REC`），点击会打开 Pages 并选中 Recorder；每行可 **Disconnect**，断开后不再写入，但配置保留。
- **命名 Filter 模块**：Pages 的 **Measurement Setup** 里可建可复用过滤（如 `CAN1:100`、`FR0:13`），Recorder 详情里选 **Input filter** 应用；改 filter 文本会同步到所有已分配 Recorder，**Disconnected** 会停掉所有下游 Recorder。Filter 只作用于文件，Trace/统计/规格仍看全总线；当前 Ethernet 录制还不会按 flow/domain 过滤。
- Recorder 模块、filter 文本、连接状态与分派关系都随工程/workspace 保存；旧工程没有 Recorder 列表时恢复一个默认 Record 1。所有 Recorder 平等，最后一个不可删除；Filter 可接到 Recorder 或观测窗口。
- **录制位置**：Recorder 的 **File** 框填**文件名或路径**（默认 `record`，自动加日期后缀），相对路径存到打开工程的 `Record/` 下；填绝对路径则按它保存；没开工程时落到程序工作目录。**Field codes…** 可插入 `{date}`、`{time}`、`{index}`，开录时展开为日期、时间和会话内序号；开录时状态行显示完整路径。
- **录制过滤**同时认两套编号：CAN 写 hex id 列表（`100, 3F4x`，`x` 为扩展帧；`CAN1:100` 只收第 1 路，裸 id 表示任意路），FlexRay 写 `FR<路>:<槽>`（如 `FR0:13`，路号是行末那个 `#n`，改了名也照旧用编号）。这个框列的是"要留什么"，不是"关掉哪条总线"，只写槽号不会让 CAN 一侧停止发送。过滤器只管文件，Trace / 统计 / 负载 / 规格仍看全总线。留空 = 全录。错误帧没有 id，过滤开启时不落文件。
- **BLF→ASC 转存**：`--convert <in> <out.asc>` 纯流式转码，时间戳 / 帧类 / 载荷原样保留。

## Trace 窗口

- **虚拟滚动**：几十万行也能流畅滚动与排序。Trace 环容量随工程保存，**上限按帧行计**（满环后按批回收，最多暂时多一个批次）——展开的信号子行不占额度，所以展开与否看得见同样多的历史帧。超出容量时最旧的帧留在内存归档（最多 100 万帧，不写磁盘），**Export Trace 会先回放归档再写热环**；超过归档上限后最旧的归档帧丢弃，热环不受影响。文件名选 `.pcap` 时导出以太网热环（以太网没有归档）。页眉最右的 **↑**（Back to top）回到最新一行（新行在上），已经在顶部时置灰；滚离顶部后按钮上会标出新帧数。列宽可拖表头边界调整、双击分隔线恢复默认宽度（随工程保存）；排序是点击时的快照，新帧仍排在最上面。
- **过滤**：总线范围 / 快速查询（`id:`、`name:`、`data:`、`dir:`、`bus:`、`addr:`、`kind:`，前缀 `-` 排除）/ 同一套高级 filter（AND/OR/NOT；字段 Direction (Rx/Tx)、Name、ID、Data、Kind、Decoded (yes/no)、Time (s)；时间段支持 ≥ / ≤ / > / <）。空条件忽略，和快速查询、总线范围同时生效。只管这个窗口的显示。
- **Filter 漏斗**：角标是当前生效的条件数；弹层里可加 Rule / Group、切 AND/OR/NOT。高级 filter 随工程保存（快速查询仍是会话状态）；点 Apply 才生效，Cancel 丢弃草稿。
- **精确地址**：普通文本是子串搜索（`13` 同时命中槽 113、槽 130 和名字里带 13 的帧）。只要这一个地址就写前缀：`id:1AB`。两套编号不互解。行右键 **Filter this ID** 写的就是精确形式。**输入不完整时不猜测**：`id:` 后不是 hex 时，整串按普通子串处理（表里通常就空了，改一个字符即恢复）。
- **点一行就是"这一行"**：左键点任一行，该行亮蓝底（与游标底色互不遮挡，同一行可以同时是"选中的"和"被标记的"）。表头提示 `已选中一行 · ↑/↓ 换行 · Ctrl+C 复制该行`。↑/↓ 按屏幕行序走（新行在上，所以 ↓ 往旧的方向），一个展开的 FlexRay 帧算一步（子行跟着父行一起亮、一起跳），到底就停住，不会把选中清掉；选中的行因过滤或裁剪不在了，下一次按键从当前最新一行重新落地。Ctrl+C 复制该行，七列与表格一致，复制结果留在选中行提示旁。两个键只在指针停在本窗口、没有输入框在打字时接管。
- **表里的两条游标 A/B**：行右键 → **Set cursor A / B** 把游标落在这一行的时刻（CAN / FlexRay / Ethernet 行都能放，一次右键只动一条），被标的行带底色（A 琥珀、B 青蓝，与 Signals 曲线同两色），表头读 `A … B … Δt +221.433 ms`（时刻给到微秒）。垃圾桶图标（Clear cursors）只在有东西可清时出现。
- **垃圾桶图标（Clear）** 清空显示与归档，测量照常进行（录制与逐报文计数都不动），过滤器不重置。
- FR 子行是否展开、Trace 选中行与 A/B 游标是会话状态；高级 filter 与列宽随工程保存。
- **快捷键**：全局 F9 启动/停止，F10 暂停/继续，F2 聚焦当前过滤框（Esc 清空），Alt+1…4 切布局（Standard），Alt+Shift+1…2 在聚焦槽位显示 Trace / Messages，Alt+Shift+P 切 Standard / Panel 模式（避开浏览器占用的 Ctrl+1…3）；Ctrl+K 命令面板、Ctrl+O 打开工程、Ctrl+S 保存工程、Ctrl+Shift+S 另存、Ctrl+E 导出、Ctrl+G 跳时间、Ctrl+Q 退出确认，**?** 打开完整快捷键列表。**弹窗或菜单打开时全局快捷键暂停**；脚本编辑器内 F9 是断点、Ctrl+S 保存 `.rxcan`，与全局含义不同。
- **拖放**：DBC Explorer 的信号可拖到 Graphic / Values 页；目标页当前是哪个面板就加到哪个观察器。工程、ASC/BLF/PCAP/PCAPNG 与 `.rxpanel` 可直接拖进窗口（拖入录制的行为与 **Open recording…** 相同：开始播放）；DBC/ARXML/FIBEX 拖进工作区或 Buses 弹窗都会打开 Buses 并显示顶部绑定条，确认目标总线后一次 Bind，不用二次拖放。不支持的文件会留在顶栏错误条里说明原因，不再只弹短暂 toast。

## 工程文件

- 工程（`.rxproj`）单文件 JSON，DBC / ARXML / FIBEX 等描述文件路径相对工程目录。
- 只写当前格式；打开旧工程时，旧 Data/Monitor 订阅会合并进 Values，旧 Bands 引用清空后由用户重新选择，其余未知字段按 serde 规则忽略。
- 新会话的 Standard 默认是 **Main + side**（Messages / Rate / Messages stats）；四个布局各自保存页面分配与分隔比例。打开工程时布局、Graphic 曲线配置与 Panel 页按文件恢复。
- 未保存的工程标签页标题带 `*`，左上角 **R** 菜单里的 **Save project** 也标为 unsaved；Panel 页的改动同样算未保存，关闭或刷新页面时浏览器会提示，避免直接丢掉改动。保存用 **Ctrl+S** 或 R 菜单。
- 坏库容错：复用报文的 mux 条件引用了不存在的开关时按"无条件"处理（显示数据而不是空解码）。
- 信号类型标记（`[u16]` / `[f32]`）按 `SIG_VALTYPE_` 声明解位模式。

