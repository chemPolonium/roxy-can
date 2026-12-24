# 架构文档

roxy-can 的结构、关键决策与不变式。用法见 `docs/usage.md`，脚本语言见 `docs/script_language.md`。

## 描述 / 线 / 计划三层

- **Description**：`model::Comm` 持有 `Cluster → Network → Frame → PDU → Signal`、ECU/connector、service。SOME/IP 的 field 布局仍在 ARXML catalog，`Comm.services` 只保存稳定身份（service/method/event/instance），避免把协议布局塞进模型。
- **Wire**：`CanFrame` / `FrRow` / `EthFrame` 保持轻量；`BusEvent` 只是把三者装进一个带 `BusRef` 的边界信封，不构造对象图。
- **Plan**：`PlanCache` 按 bus 预编译 decode/encode 计划；Recorder 通过 `BusEvent` 统一入口，热路径仍直接读原始帧。
- **ECU**：`Comm::ecu_for_node` 把 DBC node 名和 ARXML `EcuId` 对上；`ChannelView.node_ecus` 暴露同一映射，仿真角色仍以 DBC node 为准。


## 总体分层：核心 + 命令/快照边界

```
原生 canvat UI（主线程，100 ms / 10 Hz tick 驱动，立即模式绘制）
   │  写：BusCommand → 命令入口（单入口）
   │  读：Snapshot ← Arc 信箱（try_lock，拿不到沿用上一帧，永不阻塞）
   ▼
BusCore（原生宿主线程内手摇；也可由 bus-core 线程驱动）
   信道/DBC · 仿真时钟 · 发生器 · 帧源 · trace 环 · 聚合
   订阅与采样缓存 · 规格/触发器 · 录制器 · 回放 · 硬件端口
```

- **归属划分**：核心拥有全部总线状态与执行；原生 UI 拥有面板布局、弹窗与草稿态（数字/源码/路径的未提交草稿）、文字节流、状态行文案。边界记录在 `BusCommand`（事件）与一组原子旋钮（步长/容差/宽限等连续量，UI 每帧写、核心每轮读）。
- **双驱动**：原生 canvat 宿主和 CLI 当前都用 `App::blank`/`App::headless` 手摇驱动（命令同步执行、时钟手动推进；原生宿主在 100 ms（10 Hz）tick 上调 `App::update()` 推进一步并读取快照；键鼠输入仍即时响应并重绘）。`App::new` 的线程驱动保留给冒烟测试和后续宿主。两条路径共用 `BusCommand` / `Snapshot` 边界；核心对界面的隐式直读在线程驱动下当场 panic——界面层对总线的每一条读写都必须"读经快照、写经命令"。
- **纪律**：每步结束代码可编译、测试全部通过、程序可用、可发版；重构期间冻结新功能。
- **代码分工**：`src/bus.rs` 只放共享类型、常量与 `BusCore` 字段；`src/bus/kernel.rs` 放内核时间轴（`Pacemaker`、协议无关的 `BusFrame` / `FrameQueue`、统一下一次截止时间与事件投递）；`src/bus/core_command.rs` / `core_publish.rs` / `core_eth.rs` / `core_view.rs` / `core_channels.rs` / `core_models.rs` / `core_replay.rs` / `core_send.rs` / `core_run.rs` / `core_triggers.rs` / `core_someip.rs` 各放一组 `impl BusCore`，跨文件方法用 `pub(super)`，测试在 `src/bus/tests.rs`。`src/node.rs` 只留 `ScriptNode` 类型与静态检查，方法按生命周期/信号刷新/分发/出站分到 `src/node/core_*.rs`，测试在 `src/node/tests.rs`。UI 全部在 `src/native/`（见下文），`src/sample_project.rs` 生成内置样例工程。

## 核心时钟模型：一条时间轴、一个节拍器、一个事件队列

信号值全是时间的解析纯函数（任意时刻直接求值，无需积分），固定网格只有代价没有收益。内核用同一套模型覆盖仿真与回放：`Pacemaker` 负责墙钟与总线时钟的映射和暂停冻结（仿真按未暂停墙钟 1:1 推进；回放由日志时间轴和阀门决定 permission）；所有帧事件（CAN / FlexRay / 以太网，来源包括日志、硬件、发生器、回放块、Panel / 触发器 / 脚本发送及其反应）统一进入按 `(t_us, 入队顺序)` 排序的 `FrameQueue`，步内按时间戳顺序走同一条接收路径；脚本节点发送共用每步一个的反应预算（跨三种协议）。脚本定时器、超时触发器、规格 Missing 看门狗和 SOME/IP 请求超时都按总线时间排进同一套下一次截止时间，回放被挡住或静默时不会自行前进。

- **统一唤醒**：`BusCore::next_deadline` 汇总所有生产者（日志下一事件、CAN/FlexRay 发生器、回放块、脚本定时器、静默看门狗、待处理队列、回放停止目标）；空闲、停止或暂停时返回 `None`，宿主直接阻塞在命令队列上，不做固定 5 ms 轮询。真实硬件适配器仍按 1 ms 轮询接收队列（避免高速 FD 填满驱动队列）。
- **宿主**：原生宿主在 100 ms（10 Hz）tick 中推进 `App::update()`（每步按 `next_deadline` 处理事件）并渲染快照，避免文字读数刷新过快；暂停/停止时仍可响应键鼠命令；Fast 回放按批推进。线程驱动的 `App::new` 睡到 `next_deadline`，没有截止时间时阻塞等命令（仅保留 2 s DBC 自动重载检查与 Analyze 扫描轮询）。CLI 也睡到下一事件、停止目标或 `--duration` 截止时间。
- **时间戳永不量化**：槽位保留精确微秒，值在槽位时刻求值。核心超跑（醒来晚了）按原始时间戳顺序补发——正确的数据晚到，好过准时的失真数据。
- **暂停不停车**：`Pacemaker` 记下暂停起点墙钟；恢复时跳过整段暂停，仿真总线时钟冻结，回放源用 `shift_time` 平移锚点；暂停/停止时没有截止时间。
- **硬件接收**：真实适配器时接收队列按 1 ms 轮询；帧时间用适配器时间戳（Vector `timeStampSync`、Kvaser `canRead`）保留同一批内的真实间隔，只有没有驱动时间戳时才回退到轮询时刻。以太网发送在步内并入同一事件队列，在步外（空闲命令）同步落到会话。
- **唤醒精度**：Windows 默认定时器粒度不可用，需要把系统时钟分辨率拉到 1 ms；对 ≥10 ms 周期，±1 ms 抖动可接受。
- **回放时间语义**：读取器、阀门、严格数据优先、Fast 模式、原始时间基见 [replay_time.md](replay_time.md)；回放位置和速度以那份说明为准。

## 数据共享：共享分块 + 写时复制

快照在事件步发布（线程路径 Fast RX 时按 10 ms 限流；原生 UI 在 100 ms（10 Hz）tick 读取），历史数据的发布代价曾是瓶颈，所以订阅采样缓存与 trace 环都是"封存分块（只读共享，引用计数）+ 活跃尾部"的结构：克隆只是块引用计数加一条尾部拷贝，写侧改动走写时复制，不会影响 UI 持有的块。直播采样走增量追加，回填才走全量展平。

大日志 Fast 回放的批量纪律：trace 环满后按小批量（≤64 帧）回收，超出容量的旧帧直接丢弃并记录丢失位置，不写临时文件；信号历史按整个测量保留，受共享内存预算控制（默认约 1 GB），核心按 100 Hz（10 ms）采样，连续变化仍按 stride 抽稀；显示端所有曲线共享约 100 万点预算、单信号最多约 72k 点；回放 Graphic 的精确窗口另走原始日志稀疏索引与独立 LRU，不读这份显示预算；DBC 只解码实际订阅的信号，订阅按消息建索引、每步只重建一次；脚本节点的 host input 跨步复用，每步只重新解码计数变化的聚合，帧到达时只并入本帧的信号。少了任何一条，200 MB 级回放都会退化到每帧一次重排、O(n) 历史或全量订阅扫描。

trace 环只保留最近 `trace_limit` 帧；超过容量时按批丢弃最旧帧并记录首次丢失时间戳，全程不写磁盘临时文件。

## 两套编号空间，永远不要合并

CAN 的地址是 `(通道, id, 帧类)`，FlexRay 的地址是 `(路/cluster, 槽)`。两个空间各自编号，`(0,5)` 既是 CAN0 的 id 5 也是 FR0 的槽 5，所以**任何把两者拼成一张表的键都必须带协议标签**：聚合、规格、订阅信号键、触发条件、录制过滤、手动勾选的集合都是枚举化的键，而不是共享的数字。

一条相关的身份规则：**cluster 索引是身份，不是列表位置**。BLF 按帧里的 cluster 编号归属、脚本里写的是 `fr_sig(1, …)`、录制过滤里写的是 `FR1:5`，所以删除一路不会重编号其余各路；空出来的号交给下一次添加。

## 仿真节点

- **常驻核心**：`ScriptNode` 常驻核心，绑定一条信道。测量启动时从源码重编译：主块初始化全局 → `on start` → 周期定时器惰性武装（按总线时间排程）。帧的分发发生在内核事件队列的步循环里；脚本产出的发送条目由核心成帧压回同一个内核队列，与触发器的 Send / 发生器同机制（CAN / FlexRay / 以太网共用每步反应预算），因此节点会收到自己发的帧，且不会失控自环。
- **防失控**：每回调有指令预算与递归深度上限；出错的节点自动停止运行（日志留痕），重新 Apply 或重启测量恢复。`print` 走节点日志环经快照发布。
- **外部调用解析链**：内建表（编译期解析，无动态派发）→ 进程内注册表（外部仿真元件）→ 节点私有钩子。未认领的名字落运行时错误，字节码格式不因任何一条缝改变。
- **定时器**：周期定时器（错过收敛为一次触发加重同步）+ 命名一次性定时器（任意回调可武装、触发即失效）。控制操作在回调结束后排空应用，在非定时器回调里改周期记告警。

## 描述文件读取

DBC 与 ARXML 都只读：解析出的事实先进统一模型（`Cluster → Network → Frame → PDU → Signal`），DBC/FIBEX 由适配器转成同一模型，`SymbolTable` / `FrDb` / 以太网矩阵只保留文件解析、发送元数据与 UI 表格；旧解码/编码方法已仅测试可见。核心按 `DecodePlan`/`PlanCache` 解码与编码；ARXML 文档里的 mux、container、linear transformation 直接进计划。编辑与写回不在这条路径上。需要补解析时参考同目录的 roxy-arxml / roxy-dbc，但只移植读取侧事实（元数据、布局、约束），不搬序列化/往返保真代码。

- **DBC**：`CM_` 报文/信号注释、`VFrameFormat`（DLC ≤ 8 的 CAN FD 帧）、`SIG_VALTYPE_`、`SG_MUL_VAL_`、周期属性都进目录；注释与帧类在 DBC explorer 的悬停/标签里显示。
- **ARXML**：CAN 的 `SW-BASE-TYPE/BASE-TYPE-ENCODING`（`2C`、`IEEE754`）决定符号与浮点，类型名只作缺省回退；FlexRay 的 `COMPU-METHOD` 限值按 factor/offset 换算成物理量程（负 factor 交换上下界），没有可用范围时目录保持 0..0，写 Setpoint 按不夹取处理。
- **范围的下游**：目录量程同时驱动图表/Values 的刻度和 Setpoint 的夹取；未声明范围的信号不再被误夹成 0。

## 帧键：标准/扩展分家

同数值的标准帧与扩展帧是**两个不同的报文**：DBC 表、聚合与规格按帧类位区分；订阅键以集群 id + 帧类 + 名字为身份，总线路号只在路由时由集群解析。脚本与生成器按"id ≤ 0x7FF 标准、> 0x7FF 扩展"划类，`send`、`on message`、信号编解码同一规则；裸 id 场景（显示与名称回退查找）标准优先、回退到扩展帧。

## 角色模型：数据来源、角色、驱动三分离

"DBC 节点 ≠ 仿真节点"的不一致在模型层面消灭——三个正交概念各有一个事实来源：

- **总线拓扑**：唯一数据来源是 DBC（FlexRay 侧则是集群描述）。节点名单、报文与信号、发送关系全部从文件推断，程序不重复声明。
- **执行角色**：两态声明，只能命名库里已有的节点——**模拟**（本工具以它名义发送）/ **离线**（不模拟；真实节点的流量经 Real bus 模式下已连接的通道进来，或来自回放块）。**缺省即离线**，restbus 无需配置，存档里只记对缺省的偏离。切入模拟为节点补建发生器条目；退出只停发——条目、载荷、激励原样保留，切回即恢复。
- **驱动**（角色回答"谁扮演"，驱动回答"用什么跑"）：发生器条目、脚本节点、回放块三类并存，形态继续可插拔。

**Profile 档案**：`profiles/<名>.toml` 是可选覆盖层，存角色覆盖和整套硬件映射。工程自己保存当前 CAN 挂载；`--profile` 应用时用档案的 `[[hw]]` 替换它，档案没列出的总线断开。按总线名 + 节点名解析，配置有错就整份拒绝，不会只应用一半。

**DBC 自动重载 × 角色**：外部改库触发重载后，为模拟节点补建新增报文的条目但**不自动激活**——"不发送"这条约束同样适用于外部编辑与工程恢复。

## 实体表与三类驱动

- **节点的表示**：应用没有独立的 Network 页。Buses 的节点开关是角色开关（模拟/离线），Setup → Generator 按节点分组列出条目与回放块，Setup → Scripts 里绑定节点；三处都读同一份核心节点/角色模型，没有第二份拓扑。
- **回放块**：一份录制日志 + 过滤器（按发送节点或 id 列表；节点发送表取自模型的 FRAME-PORT 关系，模型是唯一来源），测量启动时装载队列、把时间归一化到首帧记 0，随后与发生器共用仿真时钟按录制间距发送（这是仿真注入；日志回放本身按容器原样，不归一化）；文件通道到工程的映射按 cluster id 记录，播放时才解析成当前路号。**仅仿真模式生效**——回放模式下日志本身就是信号源，块保持静默。块流量照常进入聚合、负载、规格与触发：它们就是总线流量。装载失败停用块并在状态行报错；新块默认停用。
- **派生信号**：脚本一行发布"名字 + 本节点算出的值"，脚本语言就是求值器，不另造第二套表达式引擎。发布为合成订阅流，键空间前缀高于真实 id，不会与帧信号的键重复；会话上限约束不同名数量（防脚本循环造名）。
- **计算通道**：工程级 `DerivedDef` 表达式同样由 core 按步采样，键为 `derived:<id>`；Variables → Computed channels 页只负责编辑，曲线/Values/State/触发器和脚本共用这条订阅流。编辑器把 `[reference]` 的解析结果存成 `sources`，core 优先使用 pinned key，缺失时才按当前订阅和总线名回退。

## 触发层与录制

条件的电平语义是这套东西的核心：**信号类条件跟随自己那一路的帧**（解不出值的一帧不动电平），**出现类条件每次运行锁存一次**（手动 Re-arm 或"清空 Trace"动作重置），**超时类每步扫描**并复用规格监视的宽限比较——所以触发器与规格的掉线判定从不冲突。

求值在每步帧循环最前，触发帧本身被写入录制文件。动作里"发送反应帧"引用的是生成器条目而非快照，所以规则在条目被编辑后依然有效；缺失条目是 no-op，不是错误。条件求值器的锁存保证反应规则对自身输出不成环。

## 工程持久化约定

- 工程是单文件 JSON，DBC 与描述文件路径相对工程目录，可整体移动。
- **只写当前格式**：新增字段带默认值，未知枚举码只丢该条不炸全局；打开旧工程时保留少量读兼容（如旧 Data/Monitor 合并进 Values、旧 Bands 引用清空），不做版本链迁移。
- **恢复不发送**：生成器条目与仿真节点恢复后静默，回放块默认停用，由用户显式开启（CLI 无头仿真是唯一例外，按文件里的 active 位武装）。
- **会话状态与工程状态**：CAN 硬件挂载（驱动 + 通道）随工程保存，打开工程时重连；Trace 行选中、Trace 光标位置等属于这一轮会话，不写入工程。

## 原生 canvat 宿主（唯一 UI）

- **范围**：启动进入 `src/native/` 的 canvat 窗口（`canvat = 0.11.0`，当前以固定 git commit `5f76d90` 引入，启用 `window` 与 `image` 特性；Direct2D/DirectWrite 原生窗口）。窗口以 `WindowConfig::borderless(true).borderless_chrome(BorderlessChrome::Integrated)` 启用 canvat 集成无边框模式：保留原生 `WS_OVERLAPPEDWINDOW` 顶层样式与 DWM 非客户区渲染（Windows 10/11 阴影、细边框、Win11 圆角以及原生最小化/最大化/贴靠动画），仅用 `WM_NCCALCSIZE` 隐藏原生标题栏，主题/背景切换不触碰窗口样式或 DWM 属性；最大化时 `WM_NCCALCSIZE` 将客户区精确固定到显示器工作区，抵消最大化窗口不可见缩放边框外扩，行 0/三键/底行/任务栏完整可见（最大化/全屏切方角）；不额外占用行，应用第 0 行同时承载 `MenuBarState` 菜单栏（Project / Layout / Setup / View）、项目名（含未保存 `*`）与 canvat 覆盖在最右 9 格的窗口控制按钮（最小化 / 最大化-还原 / 关闭，正常态保留行 0 底色并采样其前景/背景色，悬停/按下有反馈，关闭悬停为红色，全屏时隐藏）；`draw_top_menu` 用 `View::window_controls_rect()` 为按钮留位，并把标题后的空白顶栏通过 `View::add_window_drag_rect()` 注册为可拖动标题区，canvat 通过自定义 `WM_NCHITTEST` 原生提供拖动、拖到屏幕顶部最大化、左右边缘贴靠、双击最大化/还原和四边/四角整格缩放。原生界面覆盖 Standard 工作台全部主面板（Trace / Messages / Rate / Graphic / Values / State / Messages stats / Bus load / Spec / SOME/IP / Write / Recorder）、四种固定布局（Quad 先左右分列、再各列上下分槽；所有面板分隔条用零厚度矢量细线，不占字符行/列，分隔线只显示不拦截鼠标；每条分隔条在固定右上角提供 1×1 格竖向实心块 `█`（单个字符，无矢量层，固定高对比配色不依赖页眉底色；水平分栏为第一面板页眉右上角、垂直分栏为第二面板页眉右上角），悬停、拖动与双击重置均由小方块触发且优先于页眉控件，悬停/拖动时光标由 canvat 给出对应方向的双向箭头）、槽位标题栏用面板类型角色色填充、标题文字按底色亮度取黑/白、页眉切换/交换（新建面板在 Measurement Setup）、信号选择器、行/图例/曲线右键菜单、Buses、Generator、Measurement Setup（统一 Measurement 树与 Inspector；Recorder 作为特殊面板类型可进入布局槽位，含嵌套 Filter）、Replay setup（来源 / 录制 / Analyze / Channel map）、Variables、Triggers、Scripts（canvat 代码编辑器 + `.rxcan` 适配器 + 调试/测试/检查）、Panel 操作页，以及工程/样例打开、纯符号 Start/Pause/Resume 合并键与独立 Stop、Record、Run mode、Replay speed/Fast/Play for/To、上一/下一触发、回放总时长进度轨、主题切换、窗口几何持久化和未保存 Save/Discard/Cancel 确认；所有弹出窗口统一用 Esc 键或可点击的 Esc 按钮关闭。
- **模块**：
  - `mod.rs`：`WindowConfig`（图标、`state_path`、100 ms / 10 Hz tick）与跨模块绘制测试；
  - `app.rs`：持有 `App` 与 `Ui` 状态、菜单/动作/键鼠事件、信号选择器、模态分发与绝大多数跨面板命令；`Scripts` / `Variables` / `Triggers` / `Measurement` / `ReplaySetup` / `Panel` 各自在自己的模块里保存弹窗状态与事件处理；`ui.ticks` 只跟随真实窗口 tick，不随键鼠输入事件推进（避免光标/闪烁文本在鼠标移动时抖动）；
  - `draw.rs`：Standard 工作区的立即模式绘制，把表区域、图表区域、分割条与点击命中填回 `Ui` 供下一帧事件使用；顶栏菜单标题由 canvat `MenuBarState` 渲染，紧接菜单的第 1 行左侧画工具条（Start/Pause/Resume 合并为纯符号状态键 ▶/⏸/▶，独立 Stop ■ 在停止时灰显禁用、不产生命中，保留颜色、按最大符号宽度固定布局）、右侧紧接实时统计（窄窗口按宽度截断），回放模式下第 2 行画回放条；Panel 页同样保留工具条/统计与回放条，Panel 顶栏位于其下（倍率菜单 / 触发导航 / `▶ Play <时长>` 分体按钮：主体播放、右侧 `▾` 或右键打开时长预设菜单 / `Play to…` 打开目标时间确认弹窗）并把进度轨嵌在该行右侧剩余宽度中，Replay setup 只在 Setup 菜单；界面内不重复显示快捷键提示（按钮不写 F5/F9、菜单项不写 hint、状态栏/底部提示/弹窗不写 Enter/Esc 操作说明），完整快捷键表集中在 Help 弹窗；会切换文案/符号的按钮（工具条 Start/Pause/Resume、Record/REC、Mode，回放速度/Play for/播放，面板页眉 Max/Restore、Hold/Live、Overlay/Stacked、Expand/Collapse、State 时间窗等；Graphic 页眉不再有时间窗下拉菜单）用 `theme::max_label_width` 按最长候选文案预留固定宽度，点击时按钮与相邻按钮位置不变；顶栏不画左侧品牌标记，菜单只保留 Project / Layout / Setup / View（Project 把 New/Open/Save 置前，View 合并 Workspace、Theme 与 Keyboard shortcuts；不设重复的 Run 与单用途 Help 菜单，面板 Clear 不在 Setup 重复，统计条去掉重复的 Record，标题栏项目名旁不重复 Mode）；工具条只保留 Start/Pause/Resume 合并符号键 + 独立 Stop 符号键 / Record / Mode（独立下拉），不重复 Layout 与 Buses 菜单；整场仿真暂停由工具条和 F9（含 Panel 页）触发，Trace 页眉不再放暂停；暂停时 `BusCore::step`/`step_to` 直接返回，仿真时钟、发生器/脚本/触发器发送、回放、硬件轮询与 Trace/聚合接收全部停住，恢复后跳过暂停墙钟；弹窗、Panel inspector、Buses、Replay Channel map、Filter 树、Scripts 与 Triggers 表单中的选择项统一打开 canvat `MenuState` 下拉菜单（在弹窗之上绘制，选中项 `●` 标记），不再点击轮换；Buses 详情中的费率值与硬件通道选择都渲染为带 `▾` 的同一款按钮（`draw_button` 触发面），点击后打开 canvat `DropdownButton` 菜单并以按钮矩形为菜单锚点，不再混用 `SelectState` 输入框，`+ Add description…` 用统一按钮渲染；`app.rs` 把顶栏悬停/点击/左右键交给 `MenuBarState`，并把移出菜单栏/下拉菜单的 `Move` 事件继续转发给状态机以清除悬停高亮，打开的菜单在 `Open`/`Switch` 时重建下拉内容，`Close` 时同步关闭；槽位页眉菜单、工具条/弹窗下拉与右键菜单统一改用 canvat `DropdownButton`（`layout`/`layout_with_anchor` 传入完整触发命中矩形而不是 1×1 菜单锚点，普通点击松开保持打开且即使长菜单被窗口边缘夹取后与触发区重叠也不激活光标下的菜单项，只有显式拖动才驱动按下拖选；菜单打开后可见弹窗命中优先于底层触发区，重叠区域内的菜单项可正常 hover/点击/滚轮，触发区仅在未被弹窗覆盖的部分切换关闭；触发按下后仅当显式拖动离开完整触发矩形才记为拖动选择，拖走再拖回任意可见弹窗项（含重叠区）松开仍选中，仅在触发区内抖动不算拖动，拖离后不在弹窗内松开取消均由框架处理，右键忽略；槽位菜单触发矩形取页眉实际命中区），不再手搓 trigger rect / drag-release 状态；
  - `model.rs`：把核心快照/窗口配置投影成面板行模型、Buses/Generator 视图、replay id 过滤与 Panel 之外的纯选择器（不复制业务逻辑）；`exact.rs`：原始日志精确窗口引擎，`capture_context` 只在 manual-drive 核心上克隆当前 CAN/FlexRay/Ethernet 模型、replay 映射、派生定义与数据库 Arc，`ExactContext::signature()` 用于缓存失效；`query_exact_window` 用稀疏时间索引流式解码被请求信号（CAN 走 `decode_payload_only` 预计算 SignalId 集合，FR/ETH 走各自模型计划），派生通道按依赖源重算（保留窗口函数缓冲与累计积分/低通状态，必要时从日志起点扫描前缀），逐帧累加每信号的真实渲染 min/max 桶、游标持有值与 A/B 区间统计（总体标准差，与 chart 口径一致）；`query_recent_window` 在无日志可回源时用订阅的近期满帧率环形缓冲计算同一套精确窗口；`export_exact_window_csv` 复用同一 `stream_exact` 与派生求值输出真实事件时间戳 CSV（派生列重算，无法回源的合成流明确报错回退），`slice_log_window` 共用索引/流式读取输出原始 ASC/BLF/PCAP 切片；`native/exact.rs`：Graphic 面板的后台查询状态机（单 worker 线程、请求 id、旧查询取消令牌、最多 24 个窗口/60 万点 LRU、失败缓存与面板状态 `Sampled/Loading/Exact/Mixed/Failed`）；`log/time_index.rs`：ASC 每 1024 帧记录 `(t_us, 行字节偏移, 数值 base)`、BLF 每个非空 LOG_CONTAINER 记录 `(t_us, 容器偏移, base_raw)`、PCAP/PCAPNG 每 4096 帧记录 `(t_us, packet block 偏移, 接口/段状态)` 的稀疏索引与 `open_stream_near`；
  - `observation.rs`：观测配置与校验模型（依赖无关的核心纯类型）：统一 AND/OR/NOT 表达式 AST 与字段 scope，`FilterFamily`（Frame / Signal / Metric）明确区分帧过滤与信号/派生值过滤，`FrameFilter` 文本解析器同时供 Measurement Input Filter 与 Recorder Filter 使用（CAN id/通道、FR slot、`ETH<bus>:<ethertype>[:vlan=:src=:dst=:len=]` Ethernet flow）并报告非法 token，`ObservationFilter` 嵌套 Filter 树辅助函数，以及 `ObservationPlan::compile` 只读校验计划（Filter 文本/父子环/未使用分支、消费者缺失分配、高级 Filter/快速查询语法、Recorder 文本、Computed 解析/引用/循环、Trigger 的派生/SysVar/Recorder/Generator 引用）。核心热路径继续使用现有 `DecodePlan`/订阅流/`FrameQueue`，不引入每帧节点对象。
  - `theme.rs`：只负责在当前 light/dark 的 `canvat::Theme` 间切换并转交 `ThemePalette`/`table`/`popup`/`dialog`；`native/mod.rs` 在构造首帧前用 `canvat::PersistedState::load(window_state_path())` 读取同一个 `window.state` 里的 `theme=light|dark` 并恢复主题，`Ctrl+T` 与 View → Theme 切换后通过 `Context::set_state_value("theme", ...)` 写回，退出时 canvat 把主题键与 `WindowPlacement` 一起保存到该文件（无独立主题配置文件）；颜色采用“固定少量色槽（`ColorSlot`：Blue/Green/Amber/Red/Purple/Cyan/Magenta/Slate，映射到 `ThemePalette::series`）→ 主题映射 → 语义角色（`Role`：面板类型、总线类型、状态、动作、收发方向、弹窗类型）”三层，控件只请求角色（`role_color` / `role_style` / `role_fill_style`），不直接写颜色；槽位标题栏按 `PanelKind` 语义角色色填充（Trace/Messages/Rate/Graphic/Values/State 用 series 蓝/绿/琥珀/紫/青/品红，Messages stats 用 info 天蓝、Bus load 用 slate 灰、Spec 用 warning 警示橙、SOME/IP 用 accent 亮蓝、Write 用 error 红、Recorder 用 series 珊瑚红，12 类面板配色互不重复）、标题文字用 `contrast_text_color` 按 WCAG 相对亮度取黑/白，总线按 CAN/FlexRay/Ethernet 着色，状态栏、工具条、Trace/SOME/IP 收发方向、弹窗标题与 Buses 详情使用对应角色；提供基于 canvat `ButtonState` + `ControlStyle` 的统一 immediate-mode 按钮渲染，以及基于 canvat `CheckboxState` + `ControlStyle` 的 `render_checkbox`/`checkbox_width`（Filter 树与 Inspector、Triggers、Replay generators、Scripts Enabled、Generator 各 On/FD/BRS 及 Filter NOT 统一使用；原生/离屏走 2×1 格矢量直角方框/对勾，无字符回退分支）；自定义 hex 主题已移除。`chart.rs`：Graphic 的纯算术（智能 Nice 坐标轴、游标标签、采样保持、区间统计、Reference 偏移时刻与 Graphic 时间窗的约 1.5 倍率加密档位/吸附/逐级缩放/Fit 取档、Stacked lane 整数格高度/最小 2 字符/滚动上限 `stacked_lane_layout`）；`measurement.rs`：Measurement Setup 窗口（单一 Measurement 树/Inspector，不再有 Recorders/Pages 标签），树结构、展开收起、滚动、整行命中、边缘自动滚动和拖拽落点样式统一走 canvat `TreeState`/`TreeStyle`；`Simulation / Replay` 根节点数据流树（Filter 为父、直接子项与 Filter 子项混排，Recorder 作为 `PanelKind::Recorder` 与观测面板同列）、多实例面板与嵌套 Filter 管理、拖拽横幅/非法原因与落点校验、分支 AND/OR 解析/匹配（FrameFilter/Filter 表达式 AST 来自 `observation.rs`）、Recorder 有效过滤交集与持久化、Observation Plan 刷新/显示（根节点 Issue 列表、底栏摘要、Start 前写入 Write）；Recorder 槽位面板（`draw.rs` 中 `PanelKind::Recorder`，含 Inspector 共用的 Start/Stop、Connect/Disconnect 与 Slot 命令）及运行回执（写入/过滤/错误/最近错误）经 Snapshot `RecorderView` 显示在 Inspector 与槽位面板，Trace 标题显示环形缓冲 dropped 计数；`replay.rs`：Replay setup 弹窗、来源/录制/Playback queue/通道映射选择器、Analyze 进度与回放条动作（Play for 预设、`Play to…` 弹窗校验/确认播放、TrackSeek 与触发跳转）；`filter.rs`：共享 AND/OR/NOT 高级 filter 树（字段 scope、数值/文本匹配、持久化校验、命名筛选库与编辑器弹窗状态）；`panel.rs`：Panel book、画布、控件检查/编辑/运行与 `.rxpanel` 严格导入导出；`scripts.rs` / `scripts_language.rs`：Scripts 窗口与 `CodeLanguage` 适配器；`script/vm.rs` 的文件 I/O（`file_*`）与 `slice_log` 内建直接复用 `log::time_index` 的稀疏索引/切片器，节点运行期间缓存同一源的索引；`variables.rs`：系统变量 / BandSet / 派生通道；`triggers.rs`：规则编辑器与 `.rxtriggers` 文件。
- **表格与曲线**：表格用 canvat `TableState`（列宽拖拽、三态排序、虚拟滚动、内置矢量滚动条；交替行底色由 `TableStyle::row_style` / `row_alt_style` 与 `TableState::render_rows` 负责，应用不再手画深浅行；`TableStyle::vertical_lines` 默认开启、`vertical_body_lines` 默认关闭，`Theme::table` 用 `border_soft` 只在表头边界规则层绘制竖线（数据区默认无竖线，可显式开启 body 竖线），不占字符列；宿主在鼠标移动及列宽拖拽时调用 `TableState::apply_pointer_shape_mouse`（`hit_mouse` 用小数坐标，表头列宽边界左右各半格为调整命中区），悬停/拖动表头列宽边界显示 `ResizeHorizontal` 双向箭头，移出、Esc 取消、失焦或弹窗/菜单接管时恢复默认箭头）；解码结果 `DecodedSignal` 带有声明 min/max 与根据 factor/offset 推导的精度，`dbc::format_fixed_number` 按量程与精度把数值补齐到固定宽度，供 Messages 展开子行及 Panel Value/Bar 使用，避免单位随数字位数跳动；Messages 的 Data 列默认宽 24 格以完整显示 8 字节十六进制载荷；Messages 再按每条消息的展开信号块计算字段宽度（弹性制表符）对齐 `=`、值、单位、raw、label 列；Trace 行按快照指纹（含 Input filter、快速查询与高级 Filter）缓存并在排序变化时原地重排，Values / State / Bus load / Write 用 `ScrollState` 手写列表（`draw_scrollbar` 走矢量层，车道背景按所在面板/表格底色清理），Graphic / Rate / State strip 用 `View::vector` 绘制（Graphic 的 Nice 坐标轴与游标算术在 `chart.rs`；Stacked 每 lane 高度取整数格且 ≥2，左侧图例按 lane 顶端对齐并用两行显示名称/实时值（隐藏 lane 作为 `◇` 只读条目占用绘制 lane 之后的独立槽位，不散落到已绘 lane 的空白行），lane/只读条目溢出时通过图例/轴区滚轮或 Shift+滚轮按槽位滚动且图例跟随可见槽位，并显示 `ScrollState` 矢量滚动条；Overlay 图例受绘图区高度限制时尾部显示 `… +N more` 汇总被省略信号；Graphic 不画横向刻度网格线（仅右侧 Y 刻度标签、Stacked lane 实线分隔与竖向时间实线；时间映射使用完整绘图区宽度，避免右侧空白列）；`app.rs` 仅在命中 Graphic 游标线时设置 `PointerShape::ResizeHorizontal`，不再在内容区设置 `PointerShape::Hand`（悬停不会变成拖动小手；绘图区仍支持左键拖动平移），`handle_split_mouse` 不再用默认箭头覆盖该形状），Values 卡片固定为 3 行（首行使用 `ThemePalette::header` 独立底色，放标签与 raw/min/max/单位或右侧 Bar，下面两行大数字），数值用 `View::big_text`，Values Range/Bands 进度条、Panel Bar、Replay 总时长进度轨（含触发标记段）与 Analyze 进度条统一用 canvat 0.11.0 `BarStyle::draw_progress` / `draw_segments` 矢量绘制；Graphic 在回放已加载日志时：搜索行状态区分 `sampled / loading exact / EXACT / exact/sampled / exact failed`，`native/draw.rs` 以当前 `cfg.id` + 日志路径/长度/修改时间 + 模型签名 + 可见窗口/游标/A-B 范围 + 可见信号构造 `ExactViewKey`，向 `Ui.exact` 的后台 worker 请求/复用精确窗口；worker 用 `capture_context` 克隆的模型 Arcs 和日志稀疏索引流式读取，只解码可见信号，结果以窗口点预算的真实 min/max 桶常驻 LRU，不保留整份日志或全量历史；游标读数、图例当前值、A/B min/avg/max/σ/点数优先使用精确系列（派生通道重算；脚本 `emit_value`/系统变量等无法从日志回源的合成流保留 sampled 回退，混合窗口标 `exact/sampled` 并在对应曲线名后标 `[sampled]`），切换窗口时先显示 sampled 概览并取消旧请求；未录制实时输入由 `query_recent_window` 读取订阅的近期满帧率环形缓冲，概览曲线用 `observe.rs` 每采样桶 min/max 包络保留短峰，环形缓冲淘汰后回退 sampled；PNG 导出走 canvat `save_buffer_png` 离屏栅格化。Graphic 区间 CSV 在精确模式下由 `exact::export_exact_window_csv` 从原始日志流式输出真实采样时间戳宽表（不再使用 10 ms 对齐网格；派生列同样重算）；无法回源的合成流回退 `App::export_signals_keys_csv` 并在 Write 告警。绘图区右键 `Slice raw log to A/B…` 与脚本 `slice_log` 都调用 `slice_log_window`，复用同一索引与流式读取。所有列表滚轮统一由 canvat 按 `WHEEL_STEP = 3` 行/列处理：自绘列表用 `ScrollState::handle_wheel` / `handle_mouse`（区域门控并保持视口夹取），`TableState` 与 `CommandPaletteState` 内部直接走三步，`ListState` 也提供滚轮/点击/双击与 `scroll_by`；Panel inspector 接入鼠标滚轮。信号选择器与模态列表可搜索/滚动；模态通过 `View::darken` + `View::cover` 遮住底层内容；编辑字段由 `TextInputState` + 命中区域完成，提交前在宿主校验并由核心保持最终合法性。输入框统一复用 canvat `TextInputState`：`render` 记录 `last_rect`，`handle_mouse` 处理点击定位、拖动选区、双击选词、宽字符/滚动态/多行软换行坐标映射与拖出矩形安全夹取，宿主在 `handle_mouse` 中优先把焦点输入接收的点击/拖动/悬停路由过去（拖动捕获持续到左键松开，悬停设 I-beam），点击未激活字段时把光标定位到点击列；`Ctrl+C/X/V/A` 按当前焦点文本输入统一复制/剪切/粘贴/全选，并在剪切后同步搜索查询与 Trace 缓存、Filter 草稿/校验、Panel 提示等实时投影。
- **状态与命令**：快照只读，用户动作统一转成 `BusCommand`；弹窗草稿、选区、搜索框、Play for 预设/Play to 弹窗输入与进度轨矩形放 `Ui` 或模块本地状态；跨会话工程状态由 `App` 保存。新增命令必须同时在 `BusCommand`、宿主调用点落地并补真实 core 的无头测试。Buses 的 `+ Add description…` 与 Replay setup 的 `Add file…` 使用 canvat `OpenFileDialog::multiple(true)` 多选：多个描述文件依次绑定（多 cluster ARXML 暂停在当前 cluster 选择器，余下文件留在 `BusPending::remaining` 中待选完后继续），多个录制经 `App::add_replay_files` 做一次性校验与去重后加入来源；Replay setup 的 Sources（文件夹/文件来源，1..N 编号并持久化）扫描出 Recording files，每个条目带对应的 `source` 编号；点选文件（`open_log` 停驻语义）只用于 Analyze / Channel map / Preview 摘要预览，不是播放来源，双击同一行同时选中并追加到 Playback queue；Channel map（`SetReplayMap`）、生成器注入（`SetReplayGenerators`）、Analyze（`AnalyzeReplay`）都经既有命令；Play for / To 发 `ReplayPlayFor` / `ReplayPlayTo`，未运行时按顺序先入队 `SetRunMode(Replay)` 与 `StartReplay`。Playback queue 保存为工程 `replayQueue` 字段，是 Replay 模式唯一播放来源：Start 前检查队列非空（空队列在状态行报错、不退回当前预览文件），非空时 `App::replay()` 从第 1 项开始，`App::update()` 在核心发布自然结束（非手动 Stop）后自动装载并 `StartReplay` 下一项，手动 Stop/切出 Replay 会取消后续自动推进；队列播放中 `log_path` 指向当前播放项，Preview 摘要与回放条 `Queue n/N` 随当前项更新。Measurement 的 Filter（含可嵌套的 `parent` 关系与启用状态）、面板/Recorder 分配与 Disconnect 存在工程 workspace 的 `nativeMeasurement` 段（旧扁平 Filter 缺省为顶层且启用），面板实例改名/删除经 `workspace.rs` 的 `ObserverWindowKind` / `App::rename_observer_window` / `App::remove_observer_window` 落在窗口配置上（每类至少保留一个实例并清理死订阅与槽位引用），Recorder 作为 `PanelKind::Recorder` 以 recorder id 进入 `PanelRef` 槽位（删除时向剩余 Recorder/可用面板回退），Recorder 有效过滤由 `RecordFilter::intersect` 按分支逐级求交（CAN/FR/Ethernet 三套独立白名单，`deny_can`/`deny_fr`/`deny_eth` 表示交集为空而非“无约束”；Ethernet 写路径按完整 flow 过滤后再写 ASC/BLF 与 PCAP sidecar），高级 filter 树与命名筛选库存在 `nativeFilters` 段，Graphic 视图/游标/Y Lock 存在 `nativeGraphic` 段；当前布局、四种布局的槽位分配、分隔条比例与 Panel 当前页存在 `nativeWorkspace` 段，Panel 页面存在工程 `panelPages`；Replay 来源、Playback queue 与 Channel map 写入工程字段；Reference 为会话内离线基线，offset 不写入工程。最近工程列表由 shell 维护在 `%LOCALAPPDATA%\roxy-can\recent-projects.json`（保存/打开后同步，上限 8 项；`LOCALAPPDATA`/`APPDATA` 缺失时回退系统临时目录的 `roxy-can`，不使用编译机源码路径）；窗口关闭请求仅在存在未保存改动时取消关闭并显示确认弹窗，干净状态直接退出。
- **样例与持久化**：`src/sample_project.rs` 生成内置样例工程（DBC、脚本、BandSet、Panel 页、模拟发生器条目），原生 UI 与测试共用；`build.rs` 把 `roxy-can.ico` 作为 PE 资源 id 1 嵌入 exe，运行时窗口通过 `icon_resource(1)` 加载，不读取编译机源码目录；外部 `.ico` 不是运行依赖。
- **硬件探测隔离**：`src/native/model.rs` 的 `probe_hardware()` 在 Windows 非测试构建中并行启动三个隐藏子进程（`roxy-can.exe --internal-hw-probe=kvaser|vector|eth`，`CREATE_NO_WINDOW`，每个 5 s 超时），子进程只运行对应驱动的枚举并输出一行 `HardwareView` JSON；父进程合并结果。子进程非零退出码/超时/JSON 解析失败按厂商转为 `can_error` / `fr_error` / `eth_error`。`Ui` 缓存上次 `HardwareView` 并用后台线程 + mpsc 通道刷新（`NativeApp::spawn_hardware_probe` / `tick` 中的 `poll_hardware_probe`）：打开 Buses 立即显示缓存/探测中占位，不阻塞事件循环；结果回来时更新缓存与打开中的 Buses 弹窗。测试和非 Windows 构建直接调用同一组探测函数。原 `hw::enumerate_all` 合并逻辑迁入 `model.rs`，避免 UI 线程直接执行第三方 DLL FFI 或等待子进程。
- **canvat 依赖与需求**：canvat v0.11.0（固定 git commit `5f76d90`，启用 `window` 与 `image` 特性；`ThemePalette::series` 按 OKLab 感知间距重排 8 色；默认主字体链简化为 `Sarasa Fixed SC` → `SimHei`（均覆盖拉丁与 CJK，移除独立 CJK fallback 配置），缺失符号交给 DirectWrite 系统 fallback（如 Segoe UI Symbol）；缺主字形时只让缺字字符走逐格 fallback，主字体覆盖的连续文本仍按字符格零 advance/逐字形 offset 绘制）提供 `ThemePalette`/`Theme::dark()/light()`、BigText LRU、通用代码编辑器核心（`CodeEditorState` / `CodeLanguage` / `SimpleLanguage`）、`TableStyle` 交替行条纹与 `row_span_rect`/`vertical_lines`/`vertical_body_lines`、离屏 `Buffer` 渲染与 PNG 导出、像素文字层 `TextLayer`、统一像素矢量条 `BarStyle`/`BarSegment` 与 `ScrollbarStyle`（进度条、时间轴与滚动条共用同一原语）、`MenuBarState`/`MenuState`（连续整行高亮、`MenuItem::section` 分组标题、`clear_highlight` 让顶栏和工具条下拉打开时都不预亮首项、`handle_mouse` 按下-拖动-释放选择/`is_pressed`/菜单外松开关闭与触发按钮拖动捕获）、`DropdownButton`/`DropdownOutcome`（触发区 + 弹窗完整交互：完整触发矩形普通点击松开保持打开，长菜单贴边夹取与触发区重叠时松开也不激活光标下菜单项且触发按下期间忽略非拖动 `Move`（触发区内抖动 `Drag` 也不算拖动），打开后重叠区域内可见弹窗命中优先于触发区可正常显式点击；显式拖离触发区后先拖走再拖回任意可见弹窗项（含重叠区）松开选中、不在弹窗内释放取消、再次点击触发区（未被弹窗覆盖处）切换、右键忽略、键盘导航与滚轮）、`WindowConfig::borderless(true)` / `borderless_chrome(BorderlessChrome::{Integrated, Standalone, None})`（默认集成模式在应用行 0 右侧叠加最小化/最大化-还原/关闭矢量按钮、保留应用底色并采样前景/背景色、全屏隐藏；`Context::window_controls_rect()`/`View::window_controls_rect()` 查询预留区，`View::add_window_drag_rect()`/`set_window_drag_rect()` 注册标题拖动区；保留原生 `WS_OVERLAPPEDWINDOW` + DWM 渲染：`DWMWA_NCRENDERING_POLICY`、Win11 `DWMWA_WINDOW_CORNER_PREFERENCE` 圆角偏好、`DwmExtendFrameIntoClientArea` 1px 边框扩展保留圆角/细边框/阴影，`WM_NCCALCSIZE` 隐藏原生标题栏并在最大化时把客户区钉到显示器工作区（防止顶行被缩放边框外扩裁切），`WM_NCHITTEST` 提供原生拖动/拖到顶部最大化/左右贴靠/双击最大化/整格缩放，最大化/全屏切方角）与 `Context::titlebar_rows()`、`CommandPaletteState`（三步滚轮与 `refilter`）、`ScrollState`/`ListState`/`TreeState`/`TreeStyle`/`TreeNode`（通用树形行展开收起、树线前缀、全行整宽/最近行命中、键盘导航、边缘自动滚动与拖拽落点外框/高亮）、`SelectState`/`SelectFolderDialog`、`TextInputState` 鼠标选区 API（`Block` 光标保留光标下字形并在闪烁关闭时恢复、`render` 记录 `last_rect`、`handle_mouse`/`handle_mouse_rendered`、`index_at_point`/`index_at`/`index_at_mouse`、`is_mouse_dragging`；双击选词/三击全选、宽字符与 cluster 边界、软换行/滚动映射及拖出夹取）、`CheckboxState`/`CHOICE_GLYPH_WIDTH`/`CHOICE_LABEL_X`（原生/离屏矢量直角方框/对勾与圆环/圆点，无字符回退分支，和 `RadioGroupState`/`MultiSelectState` 共用 2×1 格槽位；canvat 的 ANSI 终端后端与 `--dump` 纯文本模式已移除）、`SplitState`（含 `.overlay_divider(true)` 零厚度覆盖分隔条，无缝铺满面板并用 `View::hline`/`vline` 矢量线绘制边界，分隔线仅显示不拦截鼠标；`.resize_grip(true)` 在固定右上角提供 1×1 格竖向实心块 `█` 作为唯一鼠标目标（单个普通字符，无矢量层；固定不透明底色与高对比前景色：normal 银灰、hovered 青色、dragging 琥珀色且激活态加粗），支持整格命中、悬停/拖动/双击重置、`handle_mouse_low_priority(area,event,content_claimed)` 在把手内忽略 `content_claimed` 且拖动保持捕获，`grip_rect`/`hit_grip`/`hit_divider_mouse` 查询；`grip_pointer_shape(ctrl, shift)` 与导出 `pointer_shape(axes, ctrl, shift)` / `ResizeAxes::{Horizontal, Vertical, Both}` 返回悬停/拖动光标：单轴为水平/垂直双向箭头，四向 `Both` 为 `PointerShape::ResizeAll`（Windows `IDC_SIZEALL`）且 Ctrl 锁横向返回 `ResizeVertical`、Shift 锁纵向返回 `ResizeHorizontal`（同时按住 Ctrl+Shift 恢复四向，单轴忽略修饰键）；可选 `.grip_menu(...)` 复用 `MenuState` 提供右键菜单与 `SplitEvent::GripMenuAction` 动作索引，roxy-can 暂未启用）、`ConfirmDialog`、`PersistedState::load` + `Context::state_value()`/`Context::set_state_value()`/`remove_state_value()`/`state_values()`（`WindowConfig::state_path` 同一 `key=value` 文件同时保存 `WindowPlacement` 与应用键，保留未知键并兼容旧几何文件）以及 `WindowConfig::background` 留白背景色。roxy-can 的 Scripts 窗口通过 `scripts_language.rs` 接入编辑器核心；表格、弹窗与全部自绘面板统一使用 `ThemePalette`，菜单栏使用 `MenuBarState`，分隔条用 `SplitState::render_divider`（全部面板分隔条启用 `overlay_divider(true)` 与 `resize_grip(true)`，不占字符行/列，固定右上角小方块为唯一拖拽把手；`handle_split_mouse` 把 `ui.hits` 的实际控件矩形命中作为 `content_claimed` 交给 `handle_mouse_low_priority`，小方块始终优先、其余按钮/页眉保持优先且已开始拖拽保持捕获；鼠标 Move/Drag 时按 `grip_pointer_shape(m.ctrl, m.shift)` 请求对应方向光标），未保存确认用 `ConfirmDialog`，信号/Generator 选择器用 `CommandPaletteState`，按钮用 `ButtonState`/`ControlStyle` 统一渲染，勾选项用 `CheckboxState`/`ControlStyle`（`theme::render_checkbox`）统一渲染，表格用 canvat 行条纹与表头竖线，Values/Panel 进度条、回放进度轨与 Analyze 进度走 `BarStyle`，滚动条统一走 `ScrollState::draw_scrollbar`，Replay setup 的文件夹来源走 `SelectFolderDialog`，Graphic PNG 导出走 `save_buffer_png`。框架建议记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`。

## Panel 操作页（原生实现）

- **模型**：`panel.rs` 持有 `PanelBook`（页面 id/name/宽高/控件 JSON 表）与 Edit / Operate 状态；控件类型注册表声明类型、标签、最小与默认字符格尺寸（最小统一 5×1；默认 Button 12×1 / Value 18×2 / Bar 20×2 / Lamp 12×1 / Toggle 14×1 / Setpoint 16×1）。画布默认 80×24 字符格（范围 20–400 × 5–300），X/Y/W/H 直接按字符格保存与 1:1 绘制（例如 5×1 即 5 字符宽、1 字符高），拖动和右下角缩放按字符格 1:1 取整并夹在画幅内；多页面 book 随工程 `panelPages` 保存。
- **编辑与操作**：工作区切换只在 View → Workspace 的 Standard workspace / Panel page 单选项中；Panel 页仍保留顶部播放工具条/统计与回放条，Panel 自己的顶栏位于其下；模式按钮在 `Edit` / `Operate` 间切换，与测量工具条 Mode（Simulation / Replay）区分。Edit 下点击选中、拖动移动、拖角缩放，inspector 编辑 Label/X/Y/W/H 及按类型的字段；类型下拉菜单创建控件，Target / Button Action / Frame Protocol 用下拉菜单选择，Duplicate/Delete 收尾。Operate 下 Button script 发 `BusCommand::PanelAction`，Button send 按 CAN/FR/ETH/SOME/IP 发 `PanelSendFrame` / `PanelSendFrFrame` / `PanelSendEthFrame` / `PanelSendSomeIp`；Toggle 写 SysVar 0/1；Setpoint 在底栏输入并按 target 写 SysVar 或 `PanelWriteSignal`，随后可带值触发同名脚本动作；Value/Bar/Lamp 用 `resolve_source` 读快照里的信号/派生/SysVar。
- **表单与禁用态**：`form.rs` 提供统一标签列宽（`label_column_width` / `INSPECTOR_LABEL_W`）、底部细分隔线 `footer_rule` 与裁剪后的 `footer_text`，供 Buses / Generator / Measurement Setup / Replay setup / Variables / Triggers / Scripts 共用；`draw_button_enabled` 同时控制禁用样式与是否注册命中，Toolbar Stop/Record、面板页眉按数据是否存在、回放条按队列是否为空、弹窗按钮按当前状态在无作用时灰显且不接收点击，并由空状态/工具条/回放条就地说明原因。
- **文件**：Export… 生成 `roxy-can.panel-page` v1 文档（无控件 id），Import… 严格校验格式/版本、画幅范围、控件类型与未知动作、最小尺寸、越界与重叠，失败留在底栏提示且不改动现有页面；导入成功作为新页面追加并去重名称。
- **测试**：`panel.rs` 的严格导入与导出往返单测、`app.rs` 的页面/控件编辑与运行时 Toggle 测试、`mod.rs` 的画布/inspector 渲染测试覆盖主链路；真实点击/拖动仍按验收三分人工检查。README 截图由 `native::app::tests::generate_readme_screenshots`（忽略测试，`--ignored` 运行）用示例工程在同一套离屏渲染路径上生成，避免与真实界面脱节。
## 验收三分

- **判定逻辑**用无头测试自动证明：命令组合仿真、录制回读、导出、回放、线程冒烟都在 `cargo test` 里覆盖，产品路径每一步都要过"读经快照、写经命令"。
- **原生界面**用 `cargo test` 的离屏 `Buffer` 渲染测试（140×40 与 112×32 等尺寸）和人工实机走查覆盖：主要页面、四种布局、全部主面板与工具弹窗都要在 1280×800 / 1024×768 下实际打开确认无横向溢出；`cargo clippy --all-targets -- -D warnings` 与 `cargo fmt --check` 挡住静态问题。
- **真实交互**（点击、拖拽、列宽与滚动映射、弹窗里按钮的实际效果）没有完整的自动化测试，只能人工确认：面板级改动要"打开每个页面、切换四种布局、点开每个弹窗"逐一确认。
- **Vector 台架**用 `ROXY_VECTOR_BENCH=1 cargo test vector_bench_loops -- --ignored --nocapture` 自动跑：两根对连的物理口按经典 500 kbit/s 与 FD 500/2M、5M、8M（64 字节、BRS）双向对发，按帧 id 过滤同一总线上的其他流量；物理拔插仍只能人工。
- **FlexRay 台架**：VN7640 的 FlexRay 口已用最小 ARXML 做过自检：`--vector-probe --fibex` 能解析集群、打开 ch0（`VALID_CLUSTER_CFG`），App 内 attach / start / stop 正常，`xlFrTransmit` 单发被驱动接受；空载 2 秒 drain 为 0 帧。实际收帧、槽/cycle 解码和 A/B 偏移仍需第二个节点或带流量的台架。

计时类断言都在同机对照（同一轮里先量一个基线再比），不用绝对阈值；缺测试数据的用例必须失败，不许跳过。规矩写在 CI 配置顶部。
