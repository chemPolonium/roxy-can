# roxy-can

基于 Rust 的 CAN / FlexRay / Ethernet 总线分析工具，默认使用 `canvat` 原生窗口（Standard 主面板迁移中），并保留 `--web` 本地 Web UI（axum + Preact，见 [web/README.md](web/README.md)）。多总线、每条总线加载 DBC 或 ARXML/FIBEX 描述，覆盖经典 CAN、CAN FD、错误帧与远程帧，支持 Kvaser / Vector 硬件连接、与 Vector 工具链兼容的 ASC / BLF 录制与回放、经典 PCAP / PCAPNG 以太网抓包回放与 PCAP 录制，以及类 CAPL 的仿真节点脚本。Windows x64 可执行文件见 [Releases](https://github.com/chemPolonium/roxy-can/releases)。

![Main + side: Graphic, Values and Rate](screenshot.png)

![Quad layout: Rate, Bus load, State and Write](screenshot-layouts.png)

![Focus layout with A/B signal cursors](screenshot-signals.png)

![Panel workspace in edit mode](screenshot-panel.png)

截图使用浅色主题：首图是 Main + side（Graphic / Values / Rate）；随后是 Quad（Rate / Bus load / State / Write）、Focus（曲线与 A/B 游标），最后是 Panel 操作页。

完整操作语义见 [docs/usage.md](docs/usage.md)，产品定位与体验准则见 [docs/product.md](docs/product.md)，脚本语言见 [docs/script_language.md](docs/script_language.md)。

## 功能

默认界面是 **canvat 原生 Standard 工作台**（不需要浏览器，启动即打开窗口）：顶栏 Project / Run /
Layout / Setup / View / Help 菜单与 Start / Pause / Record 工具条，Focus / Split / Main + side /
Quad 四种布局、可拖动分隔条，槽位页眉 **▾** 选择或移动面板；Trace / Messages / Rate / Graphic /
Values / State / Messages stats / Bus load / Spec / SOME/IP / Write 主面板均可显示实时数据。
Values 的大数字使用 `canvat::View::big_text` 图层；`+ Add` 打开可搜索信号选择器，右键行 / 图例
有对应操作；Graphic 点击设 A 游标，右键设 B / 清除；Buses 弹窗支持增删 CAN/FlexRay/Ethernet 总线、切换 CAN 费率、改名、绑定/移除 DBC/ARXML/FIBEX（多 cluster 可选）、切换 CAN 节点模拟、Attach/Detach CAN/FlexRay/Ethernet 硬件通道、切换 `FRAME-LENGTH` 约定与 Bus mode；
`Setup → Generator…` 打开交互式生成器：左侧按 CAN / FlexRay 总线与 Replay blocks 分组，右侧编辑发送开关、周期、Hex、FD/BRS、信号激励源（Ramp / Sine / Step / Random / Triangle / Counter）与静态物理值，添加/移除 DBC 报文、切换节点模拟、按描述声明的发送槽添加 FlexRay 条目，以及新增/复制/编辑/启用回放块（名称、总线、节点过滤、hex id 过滤、ASC/BLF 日志）；输入校验和回放加载失败就地显示。
Open project / Sample project / Open recording / Start / Stop / Pause / Record / Replay speed/Fast、
Buses / Generator 与模糊输入失败都留在状态栏（弹窗内同时就地显示），未保存改动在打开工程或退出前询问 Save / Discard / Cancel。
`Ctrl+T` 切换深/浅主题，窗口位置与大小写入 `%LOCALAPPDATA%\roxy-can\window.state`。
需要完整旧界面（Panel 操作页、Triggers / Variables / Scripts 弹窗、高级 filter 等）时用
`roxy-can --web`；原生主面板的迁移范围与剩余项见 [TODO.md](TODO.md)。

Web 界面是固定的 Web 外壳：Standard 工作区提供 **Focus / Split / Main + side / Quad**
四种布局，每个槽位用页眉菜单选面板或移动；顶栏 **Standard / 页名** 切换工作区与 Panel 页。
Trace / Messages / Rate / Graphic / Values / State / Messages stats / Bus load /
Spec / SOME/IP / Write 都可放进任意槽位；**Values / State / Trace / Messages / Graphic 可多实例**。**Layout → Pages…**（或点状态条 **Record** 直达 Recorder）集中管理实例、命名、删除与槽位，并以 Filter 为父节点展示 Measurement Setup；模块可拖到 Filter 分配，也可在行上右键（或 Shift+F10）选 Assign filter，拖到 Unassigned 解除，断开的面板空状态可直接跳到该实例的 Input filter。入口与操作见
[docs/usage.md](docs/usage.md)。下文的“窗口”指 core 的观测模型，Web 用对应页面呈现。

- **动态总线**：数量不固定，在 Buses 窗口增删、改名，每条总线单独加载 DBC 或 ARXML/FIBEX 描述；删除总线时观测器、过滤器与生成器条目自动跟着重映射。
- **DBC 解码**：复用报文只解当前那一组；值表显示枚举文本；浮点信号按位模式解码并带类型标记。
- **帧模型**：经典 CAN、CAN FD（变长载荷至 64 字节、BRS / ESI）、错误帧、远程帧；Trace 在 ID 列标 `FD` / `FD·B` 徽标。
- **观测面板与布局**：Trace、Messages、Messages stats、Rate、Graphic、Values、State、Bus load、Spec、SOME/IP、Write 都用页眉菜单放进 Focus / Split / Main + side / Quad 的任意槽位；Values / State / Trace / Messages / Graphic 支持多实例，新建后自动落到当前槽位，隐藏实例保留在 **Layout → Pages…** 里。Graphic 实例各自保存信号选择、时间窗口、游标、搜索、高级 filter、Y 轴模式与 Reference CSV；Input filter 只约束能进入实例的数据，不替它选曲线。Trace/Messages 实例共用全局行数据，但各自保存搜索、总线范围、高级 filter 和列宽。选一个已在别处的面板会交换两个槽位，Move to 直接移动当前页。Trace 保留快速查询和总线范围，搜索框旁的漏斗使用共享 AND/OR/NOT 高级 filter（Direction/Name/ID/Data/Kind/Decoded/Time）并支持时间段比较；Messages 搜索框旁的漏斗使用同一套共享 filter（Name/ID/Kind/Data）；Messages stats 使用 Label/Bus/Count/Avg cycle/Jitter/Length；Values/Graphic/State 页眉可按信号、帧、PDU 或总线过滤，漏斗里也有共享的 AND/OR/NOT 高级 filter，行可拖动排序，也可在行右键菜单里 Move up / Move down 或用 Alt+↑/↓（行序随工程保存）；**高级 filter 条件与命名 filter 库随工程保存**；Values/Graphic 可跨总线勾选信号，Graphic 还支持 **Read**（只订阅、不画 lane，游标处读数），游标线可拖动，右键菜单可居中、单删或清空；信号列表按帧收起，帧头 **All / None** 可批量增删可见信号，曲线一次加入超过 8 条会先确认，页眉 Fit 图标把时间窗拉到全部已绘制数据跨度（整个测量，受可调的共享历史内存预算限制（默认 1 GB，Setup → History memory）；显示端所有曲线共享约 100 万点预算、单信号最多约 72k 点，用 min/max 抽稀保留跨度，宽窗口按 10 ms / 100 Hz 采样，放大时按可见范围从核心回读细点，最窄窗口 100 ms；横轴刻度显示测量绝对时间（秒），右端是最新可见时刻），相机图标把当前图表导出为带游标注的 PNG；Messages 行可展开查看解码信号（按需解码），长帧可先过滤并只渲染前 50 条，消息表本身也虚拟化、只渲染视口附近的行；行右键可跳到 Trace、把整帧信号加入 Graphic/Values/State、就地建触发器或复制行；展开后的信号子行右键可只加入单个信号。
- **Panel 操作页**：顶栏 **Standard / 页名** 同时做模式和页面切换（Standard 后每个 Panel 页一项，两页就是三个标签），页名后的 **+** 新建页并进入编辑，右键页名复制/重命名/**Move To**/导入/导出/删除页面，页签过多时出现左右滚动箭头；每页独立画幅与控件；固定画布默认 1280×720、始终显示 8px 网格，**Edit / Done 在 Panel 模式下占用 Standard 里 Layout 的位置**，用 **+ Add** 菜单添加 Button / Value / Bar / Gauge / Lamp / Toggle / Setpoint 控件，拖动/缩放吸附网格；Button 的 **On click** 二选一——**Send message**（发一条 CAN / FlexRay / Ethernet / SOME/IP 报文；已知帧可按物理值编码；SOME/IP 按 service/method 字段列表填值）或 **Script action**（`on panel_action("…")`，可带数值参数），Value 只读显示信号/派生/SysVar，并按 **Bands**（`<` / `≤` 上限区段）给数字分段染色和显示文字，Bar / Gauge 按 min/max 填充并复用同一套区段，Lamp 在源值达到阈值时点亮（颜色从同一调色板选），Toggle 写 SysVar 0/1，Setpoint 写 SysVar 或 DBC 信号并按所属后端的量程夹取；页面以 `.rxpanel` 文档存进工程文件，打开工程时恢复该工程的页面；也可单独 **Export** / **Import**（严格校验类型/画幅/最小尺寸，重叠只警告不拒绝）。**Fullscreen** 覆盖应用外壳但保持浏览器窗口、画布居中不缩放。
- **Trace**：虚拟滚动（几十万行的过滤结果照样流畅），快速查询（`id:` / `name:` / `data:` / `dir:` / `bus:` / `addr:` / `kind:`，`-` 排除）和共享漏斗（Direction / Name / ID / Data / Kind / Decoded / Time，时间段支持 ≥ ≤ > <）、列头排序、右键"Filter this ID"、行游标 A/B 与 Δt 读数、点一行选中后用 ↑/↓ 走行、Ctrl+C 复制；窄槽位自动隐藏低优先列。
- **总线负载与规格监视**：按总线给线上一帧占时加权的负载与帧率（1 s 滚动窗）、12 s 帧率/负载曲线、错误帧计数；**Spec** 把实测流量与数据库声明逐条对账——Unknown / Dlc / Cycle / Missing 四类判定，容差与宽限可调，可导出 CSV。
- **Interactive Generator（节点中心）**：DBC 报文按声明周期发送，按信号拖物理值或直接改 hex；每个信号可添加 Ramp / Sine / Step / Random / Triangle / Counter 激励，也可在 Sources 里直接填静态物理值；FlexRay 条目按描述声明的发送槽和通信周期数编辑。条目在 **Setup → Generator** 里按总线编辑，行上标出所属 DBC 节点；新建默认不发送，发不发逐条由你决定，信号激励用可搜索列表添加。
- **触发器**：条件有信号越阈、ID 出现、错误帧、周期超时、FlexRay 帧到达、FlexRay 信号越阈、FlexRay 槽超时、系统变量越阈、CAN 载荷字节匹配、CAN E2E 计数器 gap/jump、以太网 flow 出现与 SOME/IP service 消息（可按 method / message type 收窄）；动作可开始/停止录制（可选择目标 Recorder 或 All recorders，带预触发上下文与 post-roll）、发反应帧（CAN / FlexRay / Ethernet 整条消息或 SOME/IP 消息；CAN 触发帧的同名信号自动镜像过去）、插入标记、清空 Trace、写系统变量或跑脚本动作。每条规则可设冷却、最大触发次数以及自己的 pre/post 录制帧数，行上单独 Re-arm；行上的 **Copy** 整条克隆规则做阈值变体；每次触发都进 Write 并可在回放条上用 **←/→**（Prev/Next trigger）跳转，Trace/曲线/Messages 的右键菜单能就地建规则；CAN、FlexRay、Ethernet flow、SOME/IP、派生信号和系统变量都能作为条件。规则可整表导出为 `.rxtriggers` 或从文件导入；导入按总线名重映射，逐条校验，失败与跳过原因留在 Triggers 窗口里。CAN 信号条件用可搜索列表一次选中帧与信号。
- **节点与脚本**：**Buses** 里每个 DBC 节点是模拟/离线开关（缺省离线）；**Setup → Generator** 按总线列出条目并在行上标节点；**Setup → Scripts** 新建或绑定节点脚本，源码保存在工程引用的独立 `.rxcan` 文件里。**Load / Save As** 管理文件，**Check** 只编译检查，**Apply** 才把检查通过的源码应用到节点，**Enabled** 是单独的运行时开关。
- **Profile 覆盖**：`profiles/<名>.toml` 可选地覆盖节点角色和整套硬件映射，配合 `--profile` 在仿真、台架、CI 之间切换。工程本身也会保存当前的 CAN 挂载；档案里的总线或节点对不上工程时整份不应用。
- **Kvaser / Vector 硬件连接**：在 Buses 里选总线和通道后点 **Attach**。CAN 挂载的驱动与通道会写进工程，下次打开自动重连；FlexRay 的端口与监听不写工程，每次启动后重新 Attach。适配器不在或被别的程序占用时，只在总线和状态栏报错，工程照常打开。CAN FD 申请失败会退回经典并注明原因，发送被线路拒绝时第一次写进 Write，之后在 Buses 行累计次数。
- **FlexRay**：可同时监听多路，每路一份自己的集群描述（FIBEX 2.x/3.x 或 AUTOSAR ARXML，中文编码无碍）。帧名与信号都按该路的描述解码，与 CAN 帧在 Trace 里按时间混排；Messages 逐帧给计数与周期均值±抖动，负载与规格照常判定；信号可订阅画曲线、进 State Tracker；帧到达与信号越阈都能作触发条件。**发送**：生成器条目、脚本、触发器和 Panel 的 FlexRay 帧在 Real bus 且端口可写时经 `xlFrTransmit` 发出，同时保留在本会话的 Trace/录制里；端口被别的程序占用而只拿到接收权时，发送会在 Write 里如实报告。Vector VN7640 的 FlexRay 口已完成枚举、按 FIBEX/ARXML 配置打开、TX 调用以及 App 内 attach/start/stop 自检；真实帧接收/回环仍待总线上有第二个节点或流量。
- **车载以太网**：Buses 加载 AUTOSAR Ethernet 矩阵（ARXML）或 FIBEX 的 CHANNEL/FRAME/PDU/SIGNAL，没有 frame 的 PDU-only ARXML 也保留 PDU 与 endpoint 清单；Buses 的 **Live port…** 可把 Npcap 接口挂到 ETH 路，实时收帧、发帧；离线 PCAP/PCAPNG 与 BLF 的以太网帧按 VLAN/长度/EtherType 匹配帧定义并解码 PDU/I-Signal；录制时 ASC/BLF 在有以太网帧时另写同名 `.eth.pcap`（纯 CAN 不产生空 sidecar），也可直接选 PCAP 格式只录 Ethernet；帧与 CAN/FlexRay 在 Trace 同表按时间混排，Messages stats 有 flow 行，信号可订阅画曲线；SOME/IP over UDP/TCP（含 Service Discovery）解码到 **SOME/IP** 页，分 Events / Services / Availability 查看 service/method/type/endpoint、ARXML 参数与 SD 可用性；Trace 导出 `.pcap`（MAC/VLAN/EtherType/载荷），ASC 导出负责 CAN/FlexRay。`FRAME-LENGTH 含 L2 头` 随工程保存。
- **统一 ARXML 导入**：Buses 的 `Import ARXML...` 一次读取文件里的全部 CAN / FlexRay / Ethernet cluster，各自建一路；CAN ARXML 读标识符/帧类、帧→PDU、I-Signal、compu/单位、PDU 周期与 ECU 端口发送方，和 DBC 共用同一套分析路径。
- **回放块**：依附于 DBC 节点——把该节点录制过的日志按 id 过滤后重新发到仿真总线上，按录制间距发送，仿真 restbus 的落地方案；行上 **Copy** 一键克隆出停用副本，改 id 过滤做变体。
- **仿真节点**：类 CAPL 的小语言编译执行，`on start` / `on message` / `on fr slot` / `on timer` / `on errorFrame` / `on signal` / `on sysvar` 事件驱动，读写 DBC 信号、收发帧、随机与波形内建，并带迟滞/防抖/边沿等状态内建和 `expect_*` 断言；`send` 超过 8 字节自动 FD，`send_fd(id, buffer[, brs])` 可强制 8 字节 FD 并可选 BRS。每个回调有指令预算，有缺陷的脚本不会卡住总线，出错节点自动停止运行。可绑定到 DBC 节点，绑定后能否发送由该节点的角色决定。编辑器三栏：处理器大纲、静态收发事实表、函数与报文速插；源码区基于 CodeMirror 6，带行号、语法高亮、搜索/替换、括号匹配、代码折叠和撤销/重做；编辑器可用页眉 **Expand** 展开为应用内全屏（Esc 先退出全屏）；Ctrl+S 保存到链接的 `.rxcan` 文件，未链接时先走 Save As。语言参考见 [docs/script_language.md](docs/script_language.md)，可运行示例见 `examples/`。
- **派生信号**：信号选择器里的 **New derived signal…** 用表达式定义虚拟通道，引用 `[Bus:Frame:Signal]` 或 `[derived:Name]`，支持 `+ - * /`、比较、`abs/sqrt/min/max/clamp/round/floor/ceil/sign/pow/log/log10/exp/mod/atan2`，以及窗口函数 `moving_avg/moving_min/moving_max/moving_rms/integral/slope`（窗口以秒为单位）、累计积分 `integral([signal])` 与一阶低通 `lowpass([signal], τ秒)`；有名称、单位和 Bands，随工程保存，可进 Graphic / Values / State，也可作触发器条件和 Panel Source；脚本 `emit_value("名", 表达式)` 也能发布同一条通道。编辑器里的 **Recompute** 按当前已加载的源历史重建全部派生通道，累计积分/低通从头重算并替换旧曲线。
- **系统变量**：CANoe 式的命名空间变量（初值 / 界限 / 工程级 BandSet 引用 / 单位 / 备注），专用窗口管理，脚本读写，同时发布为可观测流；每次测量开始复位为初值。每套 Bands 由 `<` / `≤` 上限段组成，每段可选文字和颜色，Panel 控件按 Source 选择使用哪一套，底层仍是数值。BandSet 管理页和所有选择下拉都可按名称/id 输入过滤。
- **Values**：每个信号一行，显示物理值/单位、raw、min/max 与可选 Bar；页眉 **1 col / 2 col** 切换单列或双列排列。右键行切换 **Show bar**、打开 Settings（小数位、BandSet）、**Move up / Move down** 或移除；应用了 BandSet 时 Bar 自动用区段颜色，否则按量程填充；行可拖动排序，也可聚焦行后用 Alt+↑/↓ 重排（行序与每行设置随工程保存）。
- **State Tracker**：对订阅信号的历史做状态分段——枚举标签、二进制方波、会话稳定配色，支持 Bands 区间（`<` / `≤`）与固定颜色，短区段按最短显示时长合并，区段表可导出 CSV。
- **Write 窗口**：整系统一条滚动输出——节点 `print`、装配层检查与告警、节点停止的错误、命令事件分色带时间戳；浏览器保留最近 500 行并虚拟滚动，命令执行失败同样以红色整句留痕，状态栏刷掉后仍可回查；可按类别过滤、导出文本。前端命令、文件选择与导入失败留在顶栏下的可关闭错误条里（命令错误带 **Open Write** 跳转），toast 只做完成/状态确认。
- **录制与回放**：读写 Vector ASC 与 BLF（经典 / FD / 错误 / 远程帧、FlexRay 收帧与 Ethernet 对象）；**Layout → Pages…**（或点状态条 **Record**）的 Measurement Setup 可开多个 Recorder 模块，用可复用命名 Filter（含 `CAN1:100` 通道过滤）分别并行录；每个模块独立 Start/Stop，可单独断开/连接；有以太网帧时另写同名 `.eth.pcap`（ASC/BLF 自身都已含 Ethernet，sidecar 是给 Wireshark/回放用的），也可选 PCAP 格式只录 Ethernet；自家录的文件放回去是同一批帧；`--convert` 纯流式转码。**R → Open recording…**、空工作区按钮、**Run mode → Choose recording…** 和拖入日志都会选完即切到 Replay 并播放，**R** 菜单与空工作区还列出最近录制（`recentLogs`），不必每次再找文件夹；**Setup → Replay setup** 的 Active 行只更换回放源并停住，点 ▶ / Play for / Go 才开始。播放器式控制——倍速直选、**Fast**（一次读到末尾）、按选定时长前播或到指定时间后自动暂停（都只向前）；**Setup → Replay setup** 的 **Analyze** 手动统计录制末尾时间、帧数与通道数；按时间戳顺序调度（CAN/FlexRay/Ethernet 与发生器、脚本、触发器共用内核事件队列，宿主按截止时间休眠，空闲或暂停时不轮询），不做进度条随机跳转；时间按容器原样（ASC 的起点偏移与静默照走），读取跟不上时按已交付数据降速而不是越过数据。别人的日志只带通道编号，**Setup → Replay setup** 里的 **Channel map** 把那些编号指到本工程的各路（CAN、FlexRay、以太网各一组，随工程保存）；**Analyze 完成后通道行立即出现**，不必先播放一遍。录制过滤通过命名 Filter 模块设置（CAN 写 hex、FlexRay 写 `FR0:13`）。
- **工程文件（.rxproj）**：总线与描述文件、CAN 硬件挂载、Recorder 与命名 Filter、观测窗口及各实例视图、信号选择、生成器、触发器、系统变量、BandSet、派生通道、Replay 源、Panel 页与窗口布局存一个 JSON；DBC/ARXML/FIBEX 路径相对工程目录，整个文件夹可移动。浏览器标签页标题跟随工程名，未保存时带 `*`。
- **中文字体**：Web UI 不内嵌中文字体，按系统字体显示。

## 构建与运行

需要 Rust 工具链（edition 2024）。Web UI 还需要先构建前端。

```sh
cd web && npm install && npm run build && cd ..   # 仍需要，构建 Web 静态资源给 --web 使用
cargo run                                         # 默认：canvat 原生 Standard 工作台
cargo run -- --native --project <path.rxproj>     # 原生窗口载入工程（停止状态）
cargo run -- --native --replay <path.asc|blf|pcap|pcapng> # 原生窗口载入并开始回放
cargo run -- --web                                # 旧 Web UI：http://127.0.0.1:2010
cargo run -- --web --project <path.rxproj>        # Web 载入工程（停止状态）
cargo run -- --web --replay <path.asc|blf|pcap|pcapng> # Web 载入并开始回放
```

运行测试：

```sh
cargo test
```

`cargo build --release` 产出的 exe 可以单独拷走运行：默认直接打开 canvat 原生窗口
（窗口位置/大小存 `%LOCALAPPDATA%\roxy-can\window.state`）。`--web` 模式仍内嵌前端资源，
需要先构建 `web/dist`；双击会保留一个终端窗口，服务地址和启动失败原因都打印在那里；
`--port <n>` 可换端口。`--web` 且不带 `--port` 时会在普通交互终端里自动打开默认浏览器；
**以管理员身份运行、或输出被重定向（脚本/代理运行、`cargo run > log`）时不会自动打开**——
前者会启动管理员浏览器，后者会打断浏览器的单实例握手，都会弹权限提示——按终端打印的地址
手动打开即可。`ROXY_WEB_NO_OPEN=1` 可完全关闭自动打开。Web 界面左上角 **R** 菜单的 **Exit**（或 Ctrl+Q）可带确认地停止本地 Web 服务并退出程序，与终端 Ctrl+C 走同一条优雅退出路径。

## 上手

1. 品牌菜单 **Open project…**（Ctrl+O）打开工程，或 **Sample project** 生成示例（带两条 DBC、一条会周期发帧的 `.rxcan` 脚本、一组 BandSet 和一个有控件的 Panel 页）；在 **Buses** 里加总线、加载 DBC 或 ARXML/FIBEX
2. 顶栏 **Run mode** 选 **Simulation** 或 **Replay** 后点 **▶**；回放可直接用 **Run mode → Choose recording…**（选完即播），或先在 **Setup → Replay setup** 选录制再点 ▶
3. **Buses** 里把 DBC 节点切到 **Simulated**（节点角色），并用 **Bus mode** 选 **Local only**（仅本会话，适配器停放）或 **Real bus**（适配器上线收发）；Run mode 决定数据来自 Simulation/Replay，Bus mode 只决定硬件是否上线。在 **Setup → Generator** 里逐条打开发送的报文、调数值、加激励
4. 要录制时在 **Layout → Pages… → Measurement Setup**（或直接点状态条 **Record**）里给 Recorder 选文件与 **Input filter**，用该行的 **Start / Stop** 单独控制；按 **Ctrl+S** 保存工程
5. **Spec** 页看实测流量与数据库声明的对账结果

## 命令行

脱离界面也能跑，适合放进 CI：

```sh
roxy-can --check-script <node.rxcan>            # 编译脚本，打印静态收发集与响应映射
roxy-can --project <p.rxproj> --duration 10 --stats out.csv   # 无头仿真整个工程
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
- [架构文档](docs/architecture.md)：线程模型、命令/快照边界与开发约定
- [TODO.md](TODO.md)：还没做的事

## 主要依赖

- [canvat](https://github.com/chemPolonium/canvat)：原生窗口、字符网格/矢量/大字绘制与控件原语
- [axum](https://github.com/tokio-rs/axum) + [Preact](https://preactjs.com/)：`--web` 本地 Web 宿主与前端
- [can-dbc](https://github.com/marcelbuesing/can-dbc)：DBC 解析
- [memmap2](https://github.com/Razaek/memmap2-rs)：ASC/BLF 大文件流式读取
- [flate2](https://github.com/emoryns/rust-flate2)（rust_backend）：BLF zlib 容器解压

## 许可

GPL-3.0，详见 [LICENSE](LICENSE)。测试语料与第三方声明见
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

