# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 最高优先级（可信度）

1. **Graphic 精确时间窗与区间导出**：当前 Graphic/游标/A-B 统计/区间 CSV 读的是 `SampleCache`
   稀疏历史（按最小时间窗以 1–10 ms 步长入库，事后放大不会补回被丢掉的帧，1000 Hz / 0.1 ms
   原始细节可能缺失）。这直接影响显示与导出可信度，必须优先于新功能：宽视图可以继续用轻量概览，
   但显示、游标、统计与导出必须明确区分概览和精确数据，不能把已抽稀采样当作原始结果。
   目标方案是保留轻量概览缓存（并在每桶累计 min/max 以免宽视图漏掉短峰），同时给原始日志加
   稀疏时间索引（时间区间 → ASC 行偏移 / BLF 容器 / PCAP 块），放大、游标读数、A/B 统计、
   区间 CSV 与按区间切片共用同一套可取消的精确窗口读取：只解码当前可见窗口和可见信号，
   全分辨率点按 LRU 限内存缓存，默认不把整份日志解码帧或所有信号历史常驻内存（数百 MB～2 GB
   日志解析后会膨胀数倍，按需查窗口通常只需数 MB～十余 MB）。从未录制的实时输入仅保留最近一段
   满帧率环形缓冲，回放/已录制文件则可回源任意历史窗口；精确/概览状态可复用 Graphic 现有状态行，
   不新增顶层入口。验收需覆盖：1000 Hz/0.1 ms 日志缩放回放、概览与精确窗口切换、暂停/拖动/取消
   查询、游标与 A/B 统计逐帧一致性、区间 CSV/切片与原始日志对照。
   **CANoe 的启示**：可信度来自把原始测量数据与屏幕视图分开——原始测量数据（MDF/MF4 与总线帧）
   是唯一可信源，Graphic 只是视图；宽窗口可以在**绘制阶段**按像素做 min/max 抽稀，但绝不覆盖
   原始数据，放大/游标/统计/导出都能回到原始采样复算；时间基准尽量在接口/驱动/总线采集侧确定
   （多通道同步），精度上限由硬件与信号自身采样周期决定，不应被 UI 时钟或显示网格重新对齐；
   内存与性能靠“完整日志落盘 + 稀疏索引 + 当前窗口按需加载 + 渲染抽稀”解决，而不是提前丢弃
   历史点；过滤/触发裁剪必须是用户显式选择，不能隐式发生。roxy-can 无需照搬 CANoe 的体量或功能，
   但要补上同一条契约：**屏幕可以抽稀，数据不能提前丢；任何精确结论都能回到原始日志复算，
   并明确区分概览与精确结果**。

## 原生界面后续

1. **Ethernet 录制过滤**：Measurement Setup 现已统一 Recorder 与观测面板的树/槽位界面，支持
   多实例面板管理、槽位 Recorder 面板与嵌套 Filter 级联（CAN id/通道与 FR slot）；Ethernet flow
   尚未进入 Recorder filter 文本与数据路径。
2. **主面板剩余能力**：SOME/IP Services / Availability / Database 标签与字段编辑，Spec
   容差/宽限编辑，Write 分类过滤 / 导出 / 0x 跳转。
3. **Panel 深层绑定**：已有 Button / Value / Bar / Lamp / Toggle / Setpoint 六类控件、
   Edit/Operate、字符格画布拖动缩放与严格 `.rxpanel` 导入导出；尚未接入每个
   Value/Bar/Lamp 的 BandSet 属性编辑与 LevelSet、SOME/IP 字段列表录入、已知
   CAN/FR/ETH 帧的物理值编码（当前 Send message 填 hex / 目标地址）、面板内多重撤销/重做
   与控件复制/粘贴；文本字段自身已支持鼠标选区与复制/剪切/粘贴/全选快捷键。
4. **Generator 缺口**：FlexRay 激励源与纯 CAN ARXML 静态物理值（当前 Static values 通过 DBC
   编码）。
5. **Scripts 编辑器增强**：多光标、软换行、正则搜索、step over/out 等 canvat 编辑器核心与
   适配器后续能力；行断点与行级单步已可用。
6. **窗口实机走查**：1280×800 与 1024×768 下全部标签页/弹窗无横向溢出的人工核对，以及高频
   刷新性能压测（原生离屏渲染测试已覆盖主要面板、Recorder 槽位面板、统一 Measurement Setup、Project → New project、Graphic 加密时间窗档位与弹窗的绘制；Messages Data 列 8 字节显示、Graphic 游标/平移鼠标交互、series 配色与线宽观感、顶栏/工具条/右键菜单悬停与按住拖动释放交互、集成无边框顶栏合并、原生圆角/阴影/边框、精简菜单与项目名显示、主题与窗口状态共用持久化、纯符号播放键与停止时禁用 Stop 状态、Panel 页保留播放条、Graphic lane 滚动、Stacked 两行图例对齐 lane 顶端、Overlay 图例溢出 `… +N more`、绘图区右边缘铺满、仅游标线显示水平调整光标与图例色点右移一格/槽位标题栏按观测器语义配色/黑白标题文字、统一弹窗表单底部细分隔线/标签列宽与禁用态反馈、Buses 详情动作按钮与 sim/off 边框徽标、费率/硬件统一下拉按钮、深色主题 1280×800/1024×768 主面板与弹窗渲染审计、Values 紧凑三行卡片（首行独立表头色）/Quad 先左右再上下的列/行分隔条（零厚度细线 + 固定右上角 1 格竖向实心块 `█` 拖动把手，悬停/拖动显示方向双向箭头，双击重置，小方块优先于页眉/内容）/右上角三键/拖动到顶最大化/贴靠/缩放观感仍需人工走查）。

## 观测架构后续

1. **订阅/回放细粒度运行指标**：Recorder 已显示 Written / Filtered / Errors 与最近写入错误，
   Trace 标题显示环形缓冲 dropped，Replay Block 显示队列帧数与装载错误；订阅历史预算裁剪计数、
   Recorder 单次写入延迟与 Replay 节点延迟统计仍未展开到 UI。
2. **拓扑与执行源汇总（可选、低优先）**：如需展示“网络—节点角色— Generator/Script/Replay
   驱动”的关系，只做现有 Comm / Buses / Generator / Scripts 模型的投影并放进现有窗口，不建
   第二份拓扑配置、不新增独立顶层入口。
3. **Measurement Profile 复用（等真实需求）**：只有当同一套观测/过滤/Recorder 配置需要跨工程
   或 CLI 复用时，再拆出可导入导出的 Measurement Profile；当前继续保持工程/工作区/profile
   的现有边界，不提前拆文件格式。

**canvat 框架需求**：canvat v0.11.0 已提供 `ThemePalette` 与
`Theme::dark()/light()`、BigText LRU、通用代码编辑器核心（`CodeEditorState` /
`CodeLanguage` / `SimpleLanguage`）、`TableStyle` 交替行条纹与
`row_span_rect`/`vertical_lines`、离屏 `Buffer` 渲染与 PNG 导出、像素文字层、统一像素矢量条
`BarStyle`/`BarSegment`/`ScrollbarStyle` 与矢量滚动条、菜单栏/菜单原语
（`MenuBarState` / `MenuState` 连续整行高亮 / `clear_highlight` / `MenuItem::section` /
按下-拖动-释放选择、`DropdownButton` 下拉按钮完整触发/弹窗交互（长菜单与触发区重叠时普通松开不误选，打开后重叠区域可见弹窗命中优先可正常点击，显式拖离触发区后拖走再拖回可见项仍选中）、`WindowConfig::borderless(true)` 默认集成无边框 chrome（行 0 右侧最小化/最大化-还原/关闭
矢量按钮、`window_controls_rect`、`add_window_drag_rect`、原生拖动/拖到顶部最大化/贴靠）、`BorderlessChrome` 模式与
`Context::titlebar_rows()`、`PersistedState` 与 `Context::state_value`/`set_state_value` 共享状态文件）、
`CommandPaletteState`、`SelectState`、`TextInputState`（鼠标点击定位、拖动选区、双击选词、宽字符/滚动/多行软换行映射与 `last_rect`/`handle_mouse` API）、`TreeState` / `TreeStyle` / `TreeNode`（树线、展开收起、整行/最近行命中、边缘自动滚动、拖拽落点外框）、`CheckboxState`（2×1 格矢量直角框/对勾，无字符回退；`RadioGroupState`/`MultiSelectState` 共用同一字形槽位）、`SelectFolderDialog`、`ConfirmDialog` 与
`SplitState`；默认主字体链为 `Sarasa Fixed SC` → `SimHei` 并交由 DirectWrite 处理缺符号 fallback。roxy-can 不再维护自定义 hex 调色板，表格、弹窗、按钮、列表滚动、分隔条与
文件选择全部走框架原语。后续框架建议记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`。

## 能力缺口

- **Ethernet 实时口台架验证**：Npcap 收发已接；多口/时序、VLAN offload、驱动缺失与断线恢复仍需台架验证。
- **真实语料回归**：仍缺真实 CANoe 的以太网 BLF/PCAP 与 SOME/IP ARXML 语料；现有 BLF Ethernet 布局按 `vector_blf` 参考实现并用合成对象验证。
- **ARXML XSD 校验**：CP 4.2.2 精确 schema 仍待补；R23-11 已可用。
- **测试单元进 CI**：`--test --test-json` 已能输出 JSON/退出码；CI 尚未接。

## 硬件与台架

- **Profile 通道号**：`profiles/*.toml` 的 `[[hw]]` 仍是裸索引，插第二台设备会指错口；改成按设备名匹配，或名字 + 编号双校验、错配整份拒绝。
- **Vector 拔插验收**：VN1610 的 500 kbit/s / 2 Mbit/s FD 配置与双机对连已通过；物理拔插后的 PnP 复核、其他型号与同型号多台的离线判定待补。
- **FlexRay 真实帧回环**：VN7640 FlexRay RX 口已完成枚举、FIBEX/ARXML 配置打开、TX 调用和 App attach / start / stop 自检；单口实际收帧、槽/cycle 解码与 `ab` 通道偏移仍未验收。
- **屏幕验收**：FlexRay 下拉回显、`发送被拒 ×N`、断开后端口是否真正关闭、Vector 设备拔出后的列表刷新。
- **Win10 同事机复核**：Buses 硬件探测已隔离到子进程并改为后台刷新（打开不等待驱动，崩溃/超时转为内联错误）；需在触发过
  Buses 闪退且没有 Sarasa 字体的 Windows 10 x64 同事机上确认 Buses 秒开且无卡顿、顶部菜单/按钮无文字漂移，并记录其 Windows 版本与 Kvaser/Vector/Npcap 版本。

## 零散

- 系统变量的真正字符串值；Bands 已支持数值区段，数值仍是运行时类型。Variables → Band sets 与 Values 卡片右键 Settings…（BandSet 绑定/小数位）已可用；State 行、Computed channel 与 Panel 控件的 BandSet 绑定 UI 仍待补齐。
- 同一槽两个占用帧声明同名信号时曲线会合并；守卫测试常驻，真实描述触发后再改持久格式。
- 外部仿真元件的动态库加载与沙箱边界尚未设计；当前只有 per-node `HostExternFn`。
- CSV 口径细化（State Tracker 等）等明确诉求。
- **派生信号高级数学**：已支持无状态函数（clamp / round / floor / ceil / sign / pow / log / log10 / exp / mod / atan2）、窗口函数（moving_avg / moving_min / moving_max / moving_rms / integral / slope，窗口按秒）、累计积分 `integral([signal])` 和一阶低通 `lowpass([signal], τ)`；窗口目前按每个输出点重新扫描源历史，长窗口/高采样率的增量聚合仍未实现；编辑器 Recompute 已能从已加载的源历史批量重建，但直接从尚未回放的录制文件离线扫描/计算仍未实现。
