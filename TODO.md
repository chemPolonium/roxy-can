# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 最高优先级（可信度）

1. **Graphic 精确时间窗剩余缺口**：回放 ASC/BLF 的主链路已接通——稀疏时间索引、后台精确窗口
   查询（旧请求取消、24 窗口/60 万点 LRU）、逐帧真实 min/max 渲染桶、精确游标值与 A/B 统计、
   精确事件时间戳区间 CSV，以及原始日志区间切片读取器 `slice_log_window`；单测覆盖 1000 Hz /
   100 µs、短峰保留、BLF 索引、CSV 与切片对照。仍需补齐的可信度缺口（按影响排序）：
   1. **PCAP/PCAPNG 稀疏块索引**：目前精确查询会顺序调用 `open_stream`（等价整份加载包），
      精确但慢且占内存，2 GB 抓包回放需要按 packet block/接口时间建索引；
   2. **派生/脚本/系统变量流精确化**：`Derived`、`emit_value` 合成流与 SysVar 目前没有精确
      窗口解码器，界面会标 `exact/sampled` 或回退 sampled 对齐 CSV；应让派生表达式按依赖源在
      窗口内重算（保留窗口函数状态边界）或在结果里逐曲线标注 sampled；
   3. **实时未录制输入与概览包络**：无日志可回源的实时输入仍只有采样历史；`SampleCache`
      还没在每桶累计 min/max，宽视图预览期间/纯实时会漏短峰。补近期满帧率环形缓冲与包络桶，
      同时保持内存上限；
   4. **区间切片入口**：`slice_log_window` 已有底层读取/写入和单测，但还没有接到脚本/区间导出
      的明显入口（脚本文件 I/O 与按区间批量落盘也仍未实现）；接入时继续复用同一索引与源读取，
      不新增第二套扫描器；
   5. **交互回归**：补暂停/拖动游标/窗口快速切换/取消旧查询的离屏回归，并实测 1280×800 与
      1024×768 下精确状态行无溢出（截图已随 `sampled/EXACT` 状态刷新）。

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
