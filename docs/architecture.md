# 架构文档

roxy-can 的结构、关键决策与不变式。用法见 `docs/usage.md`，脚本语言见 `docs/script_language.md`。

## 描述 / 线 / 计划三层

- **Description**：`model::Comm` 持有 `Cluster → Network → Frame → PDU → Signal`、ECU/connector、service。SOME/IP 的 field 布局仍在 ARXML catalog，`Comm.services` 只保存稳定身份（service/method/event/instance），避免把协议布局塞进模型。
- **Wire**：`CanFrame` / `FrRow` / `EthFrame` 保持轻量；`BusEvent` 只是把三者装进一个带 `BusRef` 的边界信封，不构造对象图。
- **Plan**：`PlanCache` 按 bus 预编译 decode/encode 计划；Recorder 通过 `BusEvent` 统一入口，热路径仍直接读原始帧。
- **ECU**：`Comm::ecu_for_node` 把 DBC node 名和 ARXML `EcuId` 对上；`ChannelView.node_ecus` 暴露同一映射，仿真角色仍以 DBC node 为准。


## 总体分层：核心 + 命令/快照边界

```
前端（UI 线程，60 fps 渲染）
   │  写：BusCommand → mpsc 收件箱（单入口）
   │  读：Snapshot ← Arc 信箱（try_lock，拿不到沿用上一帧，永不阻塞）
   ▼
BusCore（Web 宿主线程内手摇；也可由 bus-core 线程驱动）
   信道/DBC · 仿真时钟 · 发生器 · 帧源 · trace 环 · 聚合
   订阅与采样缓存 · 规格/触发器 · 录制器 · 回放 · 硬件端口
```

- **归属划分**：核心拥有全部总线状态与执行；Web 前端拥有面板布局、弹窗与草稿态（数字/源码/路径的未提交草稿）、文字节流、状态行文案。边界记录在 `BusCommand`（事件）与一组原子旋钮（步长/容差/宽限等连续量，前端每帧写、核心每轮读）。
- **双驱动**：Web 宿主、原生 canvat 宿主和 CLI 当前都用 `App::blank`/`App::headless` 手摇驱动（命令同步执行、时钟手动推进；原生宿主在 50 ms tick 上调 `App::update()` 推进一步并读取快照）。`App::new` 的线程驱动保留给冒烟测试和后续宿主。两条路径共用 `BusCommand` / `Snapshot` 边界；核心对前端的隐式直读在线程驱动下当场 panic——前端对总线的每一条读写都必须"读经快照、写经命令"。
- **纪律**：每步结束代码可编译、测试全部通过、程序可用、可发版；重构期间冻结新功能。
- **代码分工**：`src/bus.rs` 只放共享类型、常量与 `BusCore` 字段；`src/bus/kernel.rs` 放内核时间轴（`Pacemaker`、协议无关的 `BusFrame` / `FrameQueue`、统一下一次截止时间与事件投递）；`src/bus/core_command.rs` / `core_publish.rs` / `core_eth.rs` / `core_view.rs` / `core_channels.rs` / `core_models.rs` / `core_replay.rs` / `core_send.rs` / `core_run.rs` / `core_triggers.rs` / `core_someip.rs` 各放一组 `impl BusCore`，跨文件方法用 `pub(super)`，测试在 `src/bus/tests.rs`。`src/node.rs` 只留 `ScriptNode` 类型与静态检查，方法按生命周期/信号刷新/分发/出站分到 `src/node/core_*.rs`，测试在 `src/node/tests.rs`。Web 侧 `app/support.ts` 放保存视图的解析与小工具，`app/StatsBar.tsx` 放统计条与回放条，`app/panels.tsx` 放面板页眉、固定外壳与 Panel 页动作（上下文由 App 组装成 `PanelRenderContext` 传入）。

## 核心时钟模型：一条时间轴、一个节拍器、一个事件队列

信号值全是时间的解析纯函数（任意时刻直接求值，无需积分），固定网格只有代价没有收益。内核用同一套模型覆盖仿真与回放：`Pacemaker` 负责墙钟与总线时钟的映射和暂停冻结（仿真按未暂停墙钟 1:1 推进；回放由日志时间轴和阀门决定 permission）；所有帧事件（CAN / FlexRay / 以太网，来源包括日志、硬件、发生器、回放块、Panel / 触发器 / 脚本发送及其反应）统一进入按 `(t_us, 入队顺序)` 排序的 `FrameQueue`，步内按时间戳顺序走同一条接收路径；脚本节点发送共用每步一个的反应预算（跨三种协议）。脚本定时器、超时触发器、规格 Missing 看门狗和 SOME/IP 请求超时都按总线时间排进同一套下一次截止时间，回放被挡住或静默时不会自行前进。

- **统一唤醒**：`BusCore::next_deadline` 汇总所有生产者（日志下一事件、CAN/FlexRay 发生器、回放块、脚本定时器、静默看门狗、待处理队列、回放停止目标）；空闲、停止或暂停时返回 `None`，宿主直接阻塞在命令队列上，不做固定 5 ms 轮询。真实硬件适配器仍按 1 ms 轮询接收队列（避免高速 FD 填满驱动队列）。
- **宿主**：Web 宿主的命令与 Range 查询合并进一个请求队列；测量中按 `next_deadline` 或约 10 Hz 快照节拍唤醒，暂停/停止后只在请求或后台 Analyze 扫描时醒；Fast 回放每批读满即让出并立即读下一批，Trace 的 Web DTO 在 Fast 期间降到 4 Hz、停止后立即补齐。线程驱动的 `App::new` 同样睡到 `next_deadline`，没有截止时间时阻塞等命令（仅保留 2 s DBC 自动重载检查与 Analyze 扫描轮询）。CLI 也睡到下一事件、停止目标或 `--duration` 截止时间。
- **时间戳永不量化**：槽位保留精确微秒，值在槽位时刻求值。核心超跑（醒来晚了）按原始时间戳顺序补发——正确的数据晚到，好过准时的失真数据。
- **暂停不停车**：`Pacemaker` 记下暂停起点墙钟；恢复时跳过整段暂停，仿真总线时钟冻结，回放源用 `shift_time` 平移锚点；暂停/停止时没有截止时间。
- **硬件接收**：真实适配器时接收队列按 1 ms 轮询；帧时间用适配器时间戳（Vector `timeStampSync`、Kvaser `canRead`）保留同一批内的真实间隔，只有没有驱动时间戳时才回退到轮询时刻。以太网发送在步内并入同一事件队列，在步外（空闲命令）同步落到会话。
- **唤醒精度**：Windows 默认定时器粒度不可用，需要把系统时钟分辨率拉到 1 ms；对 ≥10 ms 周期，±1 ms 抖动可接受。
- **回放时间语义**：读取器、阀门、严格数据优先、Fast 模式、原始时间基见 [replay_time.md](replay_time.md)；回放位置和速度以那份说明为准。

## 数据共享：共享分块 + 写时复制

快照有节流（Web 宿主约 10 Hz；线程路径在事件步发布，Fast RX 时按 10 ms 限流），历史数据的发布代价曾是瓶颈，所以订阅采样缓存与 trace 环都是"封存分块（只读共享，引用计数）+ 活跃尾部"的结构：克隆只是块引用计数加一条尾部拷贝，写侧改动走写时复制，不会影响 UI 持有的块。直播采样走增量追加，回填才走全量展平。

大日志 Fast 回放的批量纪律：trace 环满后按小批量（≤64 帧）回收，回收的帧留在内存归档（上限 100 万帧），不写临时文件；Fast 回放期间 Web Trace 每 250 ms 每个 ring 只折叠最近 2k 行（仅 Trace 面板挂载时），停止后重新 seed 完整 ring；信号历史按整个测量保留，受共享内存预算控制（默认约 1 GB，Setup → History memory 可在 64 MB–64 GB 间调整），核心按 100 Hz（10 ms）采样，连续变化仍按 stride 抽稀；显示端所有曲线共享约 100 万点预算、单信号最多约 72k 点，超过约 200 万点的首屏 seed 在工作线程抽稀，放大/平移时另发可见范围查询回读核心的 min/max 点；DBC 只解码实际订阅的信号，订阅按消息建索引、每步只重建一次；脚本节点的 host input 跨步复用，每步只重新解码计数变化的聚合，帧到达时只并入本帧的信号。少了任何一条，200 MB 级回放都会退化到每帧一次重排、O(n) 历史或全量订阅扫描。

trace 超过容量时旧帧进入**内存归档**（最多 100 万帧），导出先回放归档再写热环；内存归档满后只丢弃最旧的归档帧，热环不受影响。全程不写磁盘临时文件；归档长度与热环分开计数。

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

- **节点的表示**：Web 没有独立的 Network 页。Buses 的 Nodes chip 是角色开关（模拟/离线），Setup → Generator 按节点分组列出条目与回放块，Setup → Scripts 里绑定节点；三处都读同一份核心节点/角色模型，没有第二份拓扑。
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

## 原生 canvat 宿主（Standard 主面板）

- **范围**：默认启动进入 `src/native/` 的 canvat 窗口（`canvat = 0.7.0`，仅启用 `window` 特性；Direct2D/DirectWrite 原生窗口）。当前迁移了 Standard 工作台主面板：Trace / Messages / Rate / Graphic / Values / State / Messages stats / Bus load / Spec / SOME/IP / Write、四种固定布局、槽位页眉选择/交换、信号选择器、右键行/图例/曲线菜单、完整 Buses 窗口（总线增删/改名/费率、描述绑定与移除、ARXML cluster 选择、节点角色、CAN/FR/ETH 硬件 Attach/Detach、Bus mode、硬件探测）、完整 Generator 窗口（总线/回放块分组、条目开关/周期/Hex/FD/BRS、激励源与静态物理值、可搜索的添加条目/信号列表、DBC 报文与 FR 发送槽条目、回放块新增/复制/编辑/启停/移除）、工程/样例/录制打开、Start/Stop/Pause/Record、Run mode、Replay speed/Fast、主题切换、窗口几何持久化和未保存 Save/Discard/Cancel 确认。Panel 操作页与 Triggers/Variables/Scripts 弹窗仍在 Web（`--web`）；迁移顺序见 `TODO.md`。
- **模块**：`src/native/mod.rs` 创建 `WindowConfig`（图标、`state_path`、50 ms tick）并测试绘制；`app.rs` 持有 `App` 与 `Ui` 状态、菜单/动作/键鼠事件、信号选择器与 Buses/Generator/Help/Unsaved 模态；`draw.rs` 是立即模式渲染，同时把表区域、图表区域、分割条与点击命中填回 `Ui` 供下一帧事件使用；`model.rs` 把核心快照/窗口配置投影成面板行模型、Buses/Generator 视图、replay id 过滤解析与硬件探测结果（不复制业务逻辑）；`theme.rs` 提供深/浅调色板。
- **表格与曲线**：表格用 canvat `TableState`（列宽拖拽、三态排序、虚拟滚动、内置矢量滚动条）；Trace 行按快照指纹缓存并在排序变化时原地重排，Values / State / Bus load / Write 用 `ScrollState` 手写列表，Graphic / Rate / State strip 用 `View::vector` 绘制，Values 数值用 `View::big_text`（终端/`--dump` 回退普通字符）。信号选择器与 Buses/Generator 列表可搜索/滚动，模态通过 `View::darken` + `View::cover` 遮住底层内容；Generator 的单个编辑字段和弹层列表通过 `TextInputState` + 块内命中区域完成，提交前校验版本化命令的输入并由核心保持最终合法性。
- **临时依赖**：样例工程生成仍调用 `web::write_sample_project`，移除 Web 前应提取为独立模块；原生测试覆盖 140×40 与 112×32 下全部面板绘制、Picker/Help/Buses/Generator、样例工程实时数据与 BigText 图层。
- **canvat 依赖与需求**：canvat v0.7.0 已包含 BigText 布局缓存有界 LRU（512 项）与通用代码编辑器核心（`CodeEditorState` / `CodeLanguage` / `SimpleLanguage`）；roxy-can 侧 Scripts 接入和 `.rxcan` 适配器待迁。框架建议记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`，代码编辑器设计见 `docs/canvat_code_editor_proposal.md`。

## Web 宿主与前端（`--web` 保留）

- **单进程本地服务**：axum 只监听本机（默认 `127.0.0.1:2010`）。`GET /api/state` 返回 DTO 快照；`POST /api/command` 把 `WebCommand` 翻成 `BusCommand`——默认值、合法性、总线写入都留在 core。catalog / scripts / nodes / debug / recording 等按需端点只是同一份状态的投影。
- **快照只读、写入集中**：前端轮询状态（10 Hz；Fast 回放降到 4 Hz，页面隐藏时暂停），从不改写后端数据；用户动作都通过 `Command`，由 `app.tsx` 的 `run()` 发出。新增命令要同时落到 `WebCommand`、TypeScript `Command` 与调用点，并补一条无头测试。
- **增量状态与条件轮询**：`/api/state` 按 `state_rev` / `config_rev` / `workspace_rev` / `reference_rev` 判断要返回哪些片段；`buses` / `channels` / someip 静态信息、workspace/panelPages、reference 各自缓存为 JSON 片段（DTO 也复用），动态快照只在首次请求时序列化并缓存。表格/曲线继续走 `epoch/seq` 与 `signals_epoch/signals_since` 增量；上一轮已同步且无变化时返回 304。前端每轮带 `client` 与当前挂载的 `panels`，后端按存活标签页的并集懒计算 `messages` / `values` / `states` / `stats` / `busStats` / `specRows` / `someip` / `write` 等面板专属动态段，隐藏面板沿用客户端上一份状态。Trace 帧环只在某个标签页挂载 Trace 时同步和发送（不挂载的标签页拿到 `traceEpoch = 0`，不会收到 Fast 的增量帧和结束时的 50k 帧 seed）；卡片表格按固定行高虚拟化；SignalChart 的 Min/Max 桶缓存按时间二分一次 splice 掉过期前缀，避免长回放结束时的二次方抖动。前端筛选条件编译成谓词后按行复用，空筛选走原数组快路径。
- **前端状态分层**：跨会话的布局（四种 preset、每个槽位的页面与分隔比例）、各 Graphic 实例的 A/B 游标与列宽存 localStorage 与工程 `web` 段；**Panel book 属于工程文件**，打开/新建工程时整体替换，不从 localStorage 继承；组件本地只放草稿、弹窗与选中态。布局模型在 `web/src/dockLayout.ts`，只做纯数据操作并单测；`app.tsx` 只负责把面板渲染到槽位。Trace 与 Messages 用手写虚拟化（Messages 的消息块按展开/折叠高度累加），曲线用 canvas 抽稀，没有表格/图表组件库。
- **文件交换**：浏览器上传经 `/api/upload` 分块写入 per-user 数据目录的 `.part` 文件，完成后改名，超过 256 MB 或中途失败会删除临时文件，不把整个文件读进内存；导出经 `/api/download` 流式取回；不提供任意主机路径读取。`.rxpanel` 与脚本文本在前端序列化，不经过后端。

## Panel 操作页

- **模型**：`panelPage.ts` 的控件注册表声明每类控件的创建、字段、最小/默认尺寸与补丁（Button / Value / Bar / Gauge / Lamp / Toggle / Setpoint）；页面是固定 8px 网格画布，坐标按格保存，多页面 book 随工程保存。Setpoint 用 `target` 区分 SysVar 与信号；持久格式只有 `setpoint` 一种可编辑控件，不再读取旧的 Numeric/Setpoint 页面。
- **绑定与能力**：`panelBinding.ts` 是纯选择器层——解析 source、SysVar、Bands、量程比例、弧线路径、运行中的动作集合与禁用原因；PagePanel 只负责渲染与编辑命令。`bands.ts` / `BandEditor.tsx` 与 `src/band.rs` 是 Values、State、派生通道、Panel 共用的 `<` / `≤` 上限区段模型；BandSet 由工程库持有，目标只存 `bandSetId`；DBC `VAL_` 只作为文字 fallback，不导入成区段；旧 Values/Monitor 的 cut/color 会转成区段，`legacy:*` BandSet 引用清空，系统变量的旧内联 labels/bands 不迁移。
- **SOME/IP 字段**：`WebSomeIpMember.fieldDefs` 把 ARXML 的 record/array/enum/string 展开成名称、kind、单位和枚举标签；PagePanel 按 service/method 渲染字段输入，无描述时退回 `name=value`。页面文件导入错误固定在页签下方，控件动作错误显示在页面提示条里，字段错误留在字段旁。
- **右键**：Edit 下控件、空白画布与页签各有一套上下文菜单（复制/删除；粘贴/添加/撤销；页面重命名/复制/导出/删除），统一 `role="menu"` 与 ↑/↓/Home/End/Esc，Esc 只关菜单；右键按下不触发拖动。Standard 的槽位空白区打开该槽位的面板选择/移动菜单，顶栏、状态栏等其余空白区打开全局 Start / Stop 菜单；输入框、下拉与脚本编辑器保留系统右键菜单。
- **执行链**：按钮的 **On click** 二选一、互斥——**Send message** 走 `panel_send_frame` / `panel_send_fr_frame` / `panel_send_eth_frame` / `panel_send_someip`，校验总线/地址/长度后发一条报文：CAN 帧排进本步的接收队列，像生成器帧一样计数、解码、录制并进入已连接硬件；FlexRay 帧按槽声明长度补齐后先尝试 `xlFrTransmit` 写可写端口，再注入本会话；Ethernet 按矩阵 VLAN/EtherType 与固定 MAC 从实时口发出，没有口时注入本会话 flow，长度必须与帧声明一致；SOME/IP 按 service/method/client/session/type/payload 构造 UDP 帧，有实时口时从端口发出，否则注入本会话。CAN 已知报文带 `physical` 时改由 `signals` 编码：按目录信号夹取写入、未写信号取声明初始值，载荷宽度用报文 DLC；FR/ETH 的 physical 走同一组 `signals`，宽度用槽/矩阵的声明长度；**Script action** 走 `run_panel_action` → `on panel_action`（可带数值参数）。启动/停止/暂停等仿真控制只保留在顶部工具栏，不再由面板按钮发送 `PanelAction`；组合逻辑由脚本实现；Setpoint 的 SysVar target 写 `set_sys_var`，信号 target 统一走键寻址的 `panel_write_signal`（`SigKey` 的 Can/Fr/Eth/Derived）：CAN 按统一模型夹取、用 `encode_payload` 写进 generator 基载荷、摘掉该信号的波形源并注入一帧；FlexRay 仍用描述决定当前 cycle 的占用帧，信号位置与编码取模型 plan，写可写端口后注入本会话一帧；Ethernet 按模型帧与 plan 编码，用矩阵 VLAN、`ethertype_hint`（缺省 `0x88B5`）和固定本机管理 MAC 注入一个 TX 会话帧，匹配与回读走现有 flow 解码；派生信号直接拒绝。两种 target 提交后都可带值触发同名动作。目录里既没有声明范围（max ≤ min）时按不夹取处理，与后端一致。
- **回读**：Setpoint 把目标信号按 Read 订阅（`select_signal read=true`），用同一份序列显示总线实际值；前端记录自己添加的 key，控件改绑/删除时只回收这些订阅，用户手动 Plot/Read 的信号不动。这就是面板唯一自动订阅的入口。
- **文件**：`.rxpanel` 由前端序列化，导入严格校验（类型/画幅/最小尺寸）后才作为新页面追加，不会静默丢弃；重叠允许，由编辑画布标红警告。
- **测试**：模型、选择器与导入导出有 Vitest；动作、参数与 Setpoint 写入有 Rust 无头测试（真实 core）；交互用浏览器 + CDP 实机走查。

## 验收三分

- **判定逻辑**用无头测试自动证明：命令组合仿真、录制回读、导出、回放、线程冒烟都在 `cargo test` 里覆盖，产品路径每一步都要过"读经快照、写经命令"。
- **Web 界面**用 `npm run build`（TypeScript + Vite）和浏览器实机检查覆盖：主要页面、四种布局、虚拟滚动、曲线抽稀与弹窗交互都要在 1280×800 / 1024×768 下实际打开确认。逻辑测试挡住数据错误，构建挡住类型错误，二者都挡不住的交互问题只能靠这一步。
- **真实交互**（点击、拖拽、列宽与滚动映射、弹窗里按钮的实际效果）没有完整的自动化测试，只能人工或 CDP 脚本确认：面板级改动要"打开每个页面、切换四种布局、点开每个弹窗"逐一确认。
- **Vector 台架**用 `ROXY_VECTOR_BENCH=1 cargo test vector_bench_loops -- --ignored --nocapture` 自动跑：两根对连的物理口按经典 500 kbit/s 与 FD 500/2M、5M、8M（64 字节、BRS）双向对发，按帧 id 过滤同一总线上的其他流量；物理拔插仍只能人工。
- **FlexRay 台架**：VN7640 的 FlexRay 口已用最小 ARXML 做过自检：`--vector-probe --fibex` 能解析集群、打开 ch0（`VALID_CLUSTER_CFG`），App 内 attach / start / stop 正常，`xlFrTransmit` 单发被驱动接受；空载 2 秒 drain 为 0 帧。实际收帧、槽/cycle 解码和 A/B 偏移仍需第二个节点或带流量的台架。

计时类断言都在同机对照（同一轮里先量一个基线再比），不用绝对阈值；缺测试数据的用例必须失败，不许跳过。规矩写在 CI 配置顶部。
