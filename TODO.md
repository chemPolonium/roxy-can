# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 原生界面后续

1. **Measurement Pages 实例管理**：当前 Pages & filters 只管理可见槽位的面板切换、断开与 Filter
   分配；多实例（Trace/Messages/Graphic/Values/State）的改名、删除与隐藏实例列表尚未在
   Pages 页提供（目前通过槽位菜单 New / Move 使用）。另外上游 Filter 多级/树级联与 Ethernet
   recorder 过滤仍属数据路径缺口。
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

**canvat 框架需求**：canvat v0.10.13 已提供 `ThemePalette` 与
`Theme::dark()/light()`、BigText LRU、通用代码编辑器核心（`CodeEditorState` /
`CodeLanguage` / `SimpleLanguage`）、`TableStyle` 交替行条纹与
`row_span_rect`/`vertical_lines`、离屏 `Buffer` 渲染与 PNG 导出、像素文字层、统一像素矢量条
`BarStyle`/`BarSegment`/`ScrollbarStyle` 与矢量滚动条、菜单栏/菜单原语
（`MenuBarState` / `MenuState` 连续整行高亮 / `clear_highlight` / `MenuItem::section`）、
`CommandPaletteState`、`SelectState`、`SelectFolderDialog`、`ConfirmDialog` 与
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
