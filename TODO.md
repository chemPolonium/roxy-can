# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 标定 / 调参（CCP，规划中）

目标：在 roxy-can 的 Standard 工作区提供轻量的 CCP 标定/参数修改能力，单 ECU、单连接；标定作为用户自行选择的槽位面板，不自动替换现有布局。

- **CCP 核心 MVP**：在总线核心/协议层实现 CCP master（CONNECT、GET_CCP_VERSION、EXCHANGE_ID、SET_MTA、UPLOAD、DNLOAD / SHORT_UP、超时/重试、CRO/DTO），复用现有 CAN 硬件与虚拟总线，经 `BusCommand`/`Snapshot` 与 UI 交互，不复制硬件驱动。
- **Calibration 单例面板**：用户通过槽位菜单选择放入；连接栏选择总线并填写 CRO/DTO/站地址，左侧 VALUE 参数列表 + 右侧详情/读写/读回校验；失败原因留在控件附近。
- **手工 VALUE 参数**：A2L 接入前先支持在工程中手工定义 VALUE（名称、地址、类型/字节序、factor/offset、单位、min/max、只读/可写），原始值与物理值读写。
- **轻量保存/还原**：保存当前修改与读取到的原始值（随工程保存或轻量快照），支持把选中/全部参数还原为原始值并读回确认。
- **后续 A2L**：解析 A2L 的 VALUE CHARACTERISTIC，自动填充现有标定参数模型（address、compu method、limits、unit、read-only）；CURVE/MAP 与 A2L MEASUREMENT 之后再排期。
- **后续协议**：XCP、UDS 基础诊断在 CCP 链路稳定后按实际车辆需求评估。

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
**canvat 框架需求**：canvat v0.13.0 已提供 `ThemePalette` 与
`Theme::roxy()/orange()/dark()`（低饱和冷蓝 Roxy、暖纸 Orange 与深蓝 Dark 三套主题）、BigText LRU、通用代码编辑器核心（`CodeEditorState` /
`CodeLanguage` / `SimpleLanguage`，含多光标、软换行、正则搜索/替换）、`TableStyle` 交替行条纹与
`row_span_rect`/`vertical_lines`、离屏 `Buffer` 渲染与 PNG 导出、像素文字层、统一像素矢量条
`BarStyle`/`BarSegment`/`ScrollbarStyle`（含外框与 `ThemePalette::scrollbar_style()` 主题轨道/半透明滑块）与矢量滚动条、菜单栏/菜单原语
（`MenuBarState` / `MenuState` 连续整行高亮 / `clear_highlight` / `MenuItem::section` /
按下-拖动-释放选择、`DropdownButton` 下拉按钮完整触发/弹窗交互（长菜单与触发区重叠时普通松开不误选，打开后重叠区域可见弹窗命中优先可正常点击，显式拖离触发区后拖走再拖回可见项仍选中）、`WindowConfig::borderless(true)` 默认集成无边框 chrome（行 0 右侧最小化/最大化-还原/关闭
矢量按钮、`window_controls_rect`、`add_window_drag_rect`、原生拖动/拖到顶部最大化/贴靠）、`BorderlessChrome` 模式与
`Context::titlebar_rows()`、`PersistedState` 与 `Context::state_value`/`set_state_value` 共享状态文件）、
`CommandPaletteState`、`CompletionPopupState` / `CompletionPopupStyle` / `CompletionPopupLayout` / `CompletionOutcome`（可复用单行 IDE 风格补全弹层，调用方过滤候选，状态管理选中/滚动/锚定布局/绘制/键盘与鼠标导航；鼠标滚轮只滚动候选窗口并保持选中项不变）、`SelectState`、`TextInputState`（鼠标点击定位、拖动选区、双击选词、宽字符/滚动/多行软换行映射与 `last_rect`/`handle_mouse` API）、`TreeState` / `TreeStyle` / `TreeNode`（树线、展开收起、整行/最近行命中、边缘自动滚动、拖拽落点外框）、`CheckboxState`（2×1 格矢量直角框/对勾，无字符回退；`RadioGroupState`/`MultiSelectState` 共用同一字形槽位）、`SelectFolderDialog`、`ConfirmDialog` 与
`SplitState`；默认主字体链为 `Sarasa Fixed SC` → `SimHei` 并交由 DirectWrite 处理缺符号 fallback。roxy-can 不再维护自定义 hex 调色板，表格、弹窗、按钮、列表滚动、分隔条与
文件选择全部走框架原语。后续框架建议记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`。

## 能力缺口

- **Panel 多信号控件布局**：Value 控件的 `"sources"` 有序接口与两栏多选选择器已就位，Bar 等显示控件也应支持同一组有序 `sources`；按控件高度纵向排布，每个信号占 2 行（标签 + 数值/进度条），高度增加时显示更多信号，当前只绘制第一个来源。后续增加“大字”显示选项：启用后每个信号使用 big text，并占 3 行。

- **ARXML XSD 校验**：CP 4.2.2 精确 schema 仍待补；R23-11 已可用。

## 硬件与台架

- **Profile 通道号**：`profiles/*.toml` 的 `[[hw]]` 仍是裸索引，插第二台设备会指错口；改成按设备名匹配，或名字 + 编号双校验、错配整份拒绝。
- **Vector 拔插验收**：VN1610 的 500 kbit/s / 2 Mbit/s FD 配置与双机对连已通过；物理拔插后的 PnP 复核、其他型号与同型号多台的离线判定待补。
- **FlexRay 真实帧回环**：VN7640 FlexRay RX 口已完成枚举、FIBEX/ARXML 配置打开、TX 调用和 App attach / start / stop 自检；单口实际收帧、槽/cycle 解码与 `ab` 通道偏移仍未验收。
- **屏幕验收**：FlexRay 下拉回显、`发送被拒 ×N`、断开后端口是否真正关闭、Vector 设备拔出后的列表刷新。
- **Win10 同事机复核**：Buses 硬件探测已隔离到子进程并改为后台刷新（打开不等待驱动，崩溃/超时转为内联错误）；需在触发过
  Buses 闪退且没有 Sarasa 字体的 Windows 10 x64 同事机上确认 Buses 秒开且无卡顿、顶部菜单/按钮无文字漂移，并记录其 Windows 版本与 Kvaser/Vector/Npcap 版本。

## 零散

- 系统变量的真正字符串值；Bands 已支持数值区段，数值仍是运行时类型。Variables → Band sets 与 Values 卡片右键 Settings…（BandSet 绑定/小数位）已可用；State 行与 Computed channel 的 BandSet 绑定 UI 仍待补齐（Values 卡片与 Panel Value/Bar/Lamp 已支持）。
- 同一槽两个占用帧声明同名信号时曲线会合并；守卫测试常驻，真实描述触发后再改持久格式。
- 外部仿真元件的动态库加载与沙箱边界尚未设计；当前只有 per-node `HostExternFn`。
- CSV 口径细化（State Tracker 等）等明确诉求。
- **派生信号高级数学**：已支持无状态函数（clamp / round / floor / ceil / sign / pow / log / log10 / exp / mod / atan2）、窗口函数（moving_avg / moving_min / moving_max / moving_rms / integral / slope，窗口按秒）、累计积分 `integral([signal])` 和一阶低通 `lowpass([signal], τ)`；增量窗口聚合和编辑器 Recompute 直接扫描未回放日志仍未实现（Graphic 精确窗口已按原始日志重算）。

## 暂缓（低优先，等实际需求再做）

- **SOME/IP 主面板增强**：Services / Availability / Database 标签与字段编辑先不着急；数据库的查看与编辑交给 roxy-arxml（类似 CANoe 借助 CANdb++、AUTOSAR Explorer），本工具不重复做数据库编辑器。以后有实际 SOME/IP 调试需求时，再考虑在现有事件表上补只读 Services 目录、发送字段表单或 SD Availability；不做数据库定义编辑。
- **车载以太网能力缺口**：Ethernet 实时口台架验证（Npcap 收发已接；多口/时序、VLAN offload、驱动缺失与断线恢复仍需台架验证）；真实 CANoe 以太网 BLF/PCAP 与 SOME/IP ARXML 语料回归（现有 BLF Ethernet 布局按 `vector_blf` 参考实现并用合成对象验证）。
- **Panel 的 SOME/IP 字段列表录入与 ETH 物理值编码**：当前 Panel Send message 的 SOME/IP 只填 hex、ETH 按帧/hex 发送；随车载以太网相关能力一起暂缓。
- **实机走查与性能压测**：1280×800 / 1024×768 人工走查与高频刷新压测当前不需要；离屏渲染测试已覆盖主要面板与弹窗，等实际出现卡顿或布局溢出时再做。
