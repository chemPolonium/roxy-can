# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 原生界面后续

1. **Ethernet 录制过滤**：Measurement Pages 现已支持多实例面板管理与嵌套 Filter 级联
   （CAN id/通道与 FR slot）；Ethernet flow 尚未进入 Recorder filter 文本与数据路径。
2. **主面板剩余能力**：SOME/IP Services / Availability / Database 标签与字段编辑，Spec
   容差/宽限编辑，Write 分类过滤 / 导出 / 0x 跳转。
3. **Panel 深层绑定**：已有 Button / Value / Bar / Lamp / Toggle / Setpoint 六类控件、
   Edit/Operate、字符格画布拖动缩放与严格 `.rxpanel` 导入导出；尚未接入每个
   Value/Bar/Lamp 的 BandSet 属性编辑与 LevelSet、SOME/IP 字段列表录入、已知
   CAN/FR/ETH 帧的物理值编码（当前 Send message 填 hex / 目标地址）、面板内多重撤销/重做
   与剪贴板快捷键。
4. **Generator 缺口**：FlexRay 激励源与纯 CAN ARXML 静态物理值（当前 Static values 通过 DBC
   编码）。
5. **Scripts 编辑器增强**：多光标、软换行、正则搜索、step over/out 等 canvat 编辑器核心与
   适配器后续能力；行断点与行级单步已可用。
6. **窗口实机走查**：1280×800 与 1024×768 下全部标签页/弹窗无横向溢出的人工核对，以及高频
   刷新性能压测（原生离屏渲染测试已覆盖主要面板与弹窗的绘制）。

## 观测架构演进（增量，不重写热路径）

1. **统一过滤语义与配置校验**：把 Frame Filter（总线/id/方向/帧类）与 Signal Filter（信号/派生值
   条件）分成明确的语义类型；快速搜索、高级 Filter、Measurement Input Filter、Recorder Filter
   共享同一套解析/校验规则，但保留各自 UI 入口。Filter 树继续作为分支继承/启停/分配层保留，
   底层编译成表达式，不删除树也不另造第二套表达式求值器（派生/脚本已有求值器）。
2. **增量 Observation Plan**：把 Filter 树、面板/Recorder 分配、派生通道、Trigger 与 Recorder
   引用在启动测量/配置变化时编译成只读的校验计划，提前报告缺失引用、非法过滤文本、依赖成环与
   空消费者；继续复用现有 `DecodePlan` / 订阅流 / `FrameQueue`，不引入每帧动态节点对象、通用
   DAG 执行引擎或新的 Producer trait。
3. **重路径运行诊断**：Recorder / Replay Block / Trace / 订阅路径补丢帧数、队列深度/溢出、
   写入失败与最近延迟等可见状态（Recorder 不能只显示 Recording/Idle），在对应窗口或状态行
   就地显示，不能只靠短暂提示。
4. **拓扑与执行源汇总（可选、低优先）**：如需展示“网络—节点角色— Generator/Script/Replay
   驱动”的关系，只做现有 Comm / Buses / Generator / Scripts 模型的投影并放进现有窗口，不建
   第二份拓扑配置、不新增独立顶层入口。
5. **Measurement Profile 复用（等真实需求）**：只有当同一套观测/过滤/Recorder 配置需要跨工程
   或 CLI 复用时，再拆出可导入导出的 Measurement Profile；当前继续保持工程/工作区/profile
   的现有边界，不提前拆文件格式。

**canvat 框架需求**：canvat v0.10.13 已提供 `ThemePalette` 与
`Theme::dark()/light()`、BigText LRU、通用代码编辑器核心（`CodeEditorState` /
`CodeLanguage` / `SimpleLanguage`）、`TableStyle` 交替行条纹与
`row_span_rect`/`vertical_lines`、离屏 `Buffer` 渲染与 PNG 导出、像素文字层、统一像素矢量条
`BarStyle`/`BarSegment`/`ScrollbarStyle` 与矢量滚动条、菜单栏/菜单原语
（`MenuBarState` / `MenuState` 连续整行高亮 / `clear_highlight` / `MenuItem::section`）、
`CommandPaletteState`、`SelectState`、`TreeState` / `TreeStyle` / `TreeNode`（树线、展开收起、整行/最近行命中、边缘自动滚动、拖拽落点外框）、`SelectFolderDialog`、`ConfirmDialog` 与
`SplitState`。roxy-can 不再维护自定义 hex 调色板，表格、弹窗、按钮、列表滚动、分隔条与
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

## 零散

- 系统变量的真正字符串值；Bands 已支持数值区段，数值仍是运行时类型。
- 同一槽两个占用帧声明同名信号时曲线会合并；守卫测试常驻，真实描述触发后再改持久格式。
- 外部仿真元件的动态库加载与沙箱边界尚未设计；当前只有 per-node `HostExternFn`。
- CSV 口径细化（State Tracker 等）等明确诉求。
- **派生信号高级数学**：已支持无状态函数（clamp / round / floor / ceil / sign / pow / log / log10 / exp / mod / atan2）、窗口函数（moving_avg / moving_min / moving_max / moving_rms / integral / slope，窗口按秒）、累计积分 `integral([signal])` 和一阶低通 `lowpass([signal], τ)`；窗口目前按每个输出点重新扫描源历史，长窗口/高采样率的增量聚合仍未实现；编辑器 Recompute 已能从已加载的源历史批量重建，但直接从尚未回放的录制文件离线扫描/计算仍未实现。
