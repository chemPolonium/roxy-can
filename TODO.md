# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## canvat 原生后续

原生迁移主链路已完成并移除 Web 宿主：Standard 主面板、Buses、Generator、Measurement Setup
（Recorders / Pages & filters）、Replay setup（来源 / 录制 / Analyze / 通道映射）、回放条
（Play for / To / 触发跳转 / 总时长矢量进度轨）、Variables、Triggers、Scripts（canvat 代码编辑器 +
`.rxcan` 适配器 + 调试/测试/检查）、Panel 操作页、样例工程提取与 `--web` / axum / Preact 删除
都已完成。剩余增强按实际影响排序：

1. **Measurement Pages 实例管理**：当前 Pages & filters 只管理可见槽位的面板切换、断开与 Filter
   分配；多实例（Trace/Messages/Graphic/Values/State）的改名、删除与隐藏实例列表尚未在原生的
   Pages 页提供（目前通过槽位菜单 New / Move 使用）。另外上游 Filter 多级/树级联与 Ethernet
   recorder 过滤仍属数据路径缺口。
2. **主面板进阶能力**：SOME/IP Services / Availability / Database 标签与字段编辑，Spec
   容差/宽限编辑，Write 分类过滤 / 导出 / 0x 跳转。Graphic 的多游标/缩放平移/智能轴/Reference
   offset 与叠加/共享 AND/OR/NOT filter 树与命名筛选库/最大化 A/B 读数统计与区间 CSV/PNG 导出，
   以及表格 canvat 交替行条纹均已完成（见 `README.md` 与 `docs/usage.md`）。
3. **Panel 深层绑定**：已有 7 类控件、Edit/Operate、画布按格拖动缩放、严格 `.rxpanel` 导入导出；
   尚未接入每个 Value/Bar/Lamp 的 BandSet 属性编辑与 LevelSet、SOME/IP 字段列表录入、
   已知 CAN/FR/ETH 帧的物理值编码（当前 Send message 填 hex / 目标地址）、面板内多重撤销/重做
   与剪贴板快捷键。**Gauge 控件计划弃用**：不再扩展，也不加入 canvat；后续清理时移除控件注册
   与旧页面兼容时可给明确提示。
4. **Generator 缺口**：FlexRay 激励源与纯 CAN ARXML 静态物理值（当前 Static values 通过 DBC
   编码）。
5. **Scripts 编辑器增强**：多光标、软换行、正则搜索、step over/out 等 canvat 编辑器核心与
   适配器后续能力；行断点与行级单步已可用。
6. **窗口实机走查**：1280×800 与 1024×768 下全部标签页/弹窗无横向溢出的人工核对，以及高频
   刷新性能压测（原生离屏渲染测试已覆盖主要面板与弹窗的绘制）。

**canvat 框架需求**：canvat v0.10.10 已落地 `ThemePalette`（surface/border/text/语义色与
series/state 色板，`Theme::dark()/light()` 及所有样式都由它推导）、BigText LRU（512 项）、
通用代码编辑器核心、`TableStyle` 交替行条纹（`row_style` / `row_alt_style` +
`TableState::render_rows`）、离屏 `Buffer` 渲染 / PNG 导出（`render_buffer` /
`save_buffer_png`）、像素文字层（`TextLayer`）、统一像素矢量条 `BarStyle` / `BarSegment` /
`ScrollbarStyle`（进度条、多段时间轴与滚动条共用）、菜单栏/菜单原语（`MenuBarState`
悬停切换、`MenuState` 连续整行选中高亮、`MenuItem::section` 分组标题与独立分隔线样式）、
`CommandPaletteState` 的滚轮滚动/公开 `refilter`、统一 3 行/列滚轮步长的 `ScrollState` /
`ListState` / `ListEvent` 鼠标控制、`SelectFolderDialog` 系统文件夹选择器以及默认开启的
`TableStyle::vertical_lines` 默认表头边界规则竖线（数据区需显式开启 `vertical_body_lines`）、表格列宽拖动时的水平调整光标、以及全屏/最大化网格外留白使用当前主题背景色（`WindowConfig::background` / `Context::set_background_color`）
（`TableState::pointer_shape_at` / `apply_pointer_shape` + `Context::reset_cursor`）；roxy-can 不再
维护自定义 hex 调色板，分隔条、确认弹窗、选择器、列表滚动、文件夹选择与按钮也都改用框架原语。
后续框架建议记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`，代码编辑器设计见
`docs/canvat_code_editor_proposal.md`。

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
- **旧 tag 的 Vector 语料**：当前 HEAD 的 FlexRay 测试语料已改为自造；旧 commit 与 tag（v0.17.x 的原始文件、v0.18–v0.48 的 gzip fixture）仍含 Vector demo，彻底清除需要重写历史并重打 tag。
