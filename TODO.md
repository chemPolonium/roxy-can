# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## canvat 原生迁移

**迁移顺序评估**：优先让原生窗口能独立完成“打开→配置总线→仿真/录制/回放→观测”的主链路，
再迁移依赖观测/变量模型的自动化界面，Panel 与高复杂组件靠后，Scripts 接入 canvat 代码编辑器，
最后才移除 Web 宿主：

1. **Standard 主面板**（已完成）：默认启动进入 canvat 原生窗口，含 Focus / Split / Main + side / Quad、槽位页眉选择/交换、Trace / Messages / Rate / Graphic / Values / State / Messages stats / Bus load / Spec / SOME/IP / Write、信号选择器、行/图例/曲线右键菜单、Graphic A/B 游标、Values 大数字 BigText、打开工程/样例/录制、Start/Stop/Pause/Record、Run mode、Replay speed/Fast、深浅主题、窗口几何持久化、未保存 Save/Discard/Cancel 确认。
2. **Buses 完整窗口**（已完成）：总线列表 + 选中总线详情；CAN/FR/ETH 增删、CAN 费率切换、CAN/FR 改名、绑定/移除 DBC/ARXML/FIBEX（ARXML 多 cluster 选择）、CAN 节点模拟开关、CAN 硬件通道 Attach/Detach、FR 端口 Attach/Detach、ETH live port Attach/Detach 与 `FRAME-LENGTH` 开关、Bus mode Local only/Real bus、硬件刷新；内联错误与移除总线确认。
3. **Generator 完整窗口**（已完成）：左侧 CAN / FlexRay 总线与 Replay blocks 分组，右侧条目与块编辑；CAN 条目开关、周期、Hex、FD/BRS、可搜索的 Add message/Source 列表、Ramp/Sine/Step/Random/Triangle/Counter 激励源与 lo/hi/period/phase/redraw/seq、Static values 物理值编码、All on/All off/Simulate nodes、移除条目；FlexRay 条目按描述声明的发送槽添加并编辑开关/周期/Hex；Replay blocks 新增/复制/编辑/启停/移除（名称、总线、节点过滤、hex id 过滤、ASC/BLF 日志），输入校验和块加载失败内联显示。尚未迁：Generator 内的 FlexRay 激励源与纯 CAN ARXML 静态物理值（见能力缺口）。
4. **测量设置**：Recorders 列表/路径/格式/过滤、Replay setup（选录制/Analyze/通道映射/倍速/Fast）、Pages/Input filter/Disconnect 与命名 filter 管理。
5. **Variables**：System Variables、BandSets、Derived 信号表达式与 Recompute。
6. **Triggers**：条件/动作编辑器、冷却/最大次数/pre-post、Re-arm/Copy、`.rxtriggers` 导入导出；依赖前面的信号/变量/派生模型。
7. **Panel 操作页**：字符网格画布、`.rxpanel` v1 导入/转 v2、编辑/拖动/缩放与控件属性；先不着急，等自动化模型稳定后再评估。
8. **主面板进阶能力**：共享 AND/OR/NOT 高级 filter 树与每实例搜索，Values/State/Graphic 搜索，Graphic Y 轴模式/Reference CSV/缩放与 PNG 导出，SOME/IP Services / Availability / Database 标签与字段编辑，Spec 容差/宽限编辑，Write 分类过滤/导出/0x 跳转。
9. **Scripts 弹窗**：canvat v0.7.0 已提供 `CodeEditorState` / `CodeLanguage`；接入 roxy-can 的 `.rxcan` 语言适配器（高亮/补全/签名/outline/诊断映射与断点/调试，按 `docs/canvat_code_editor_proposal.md` 推进），编辑器本体不自己实现。
10. **移除 Web 宿主**：样例行生成暂时复用 `web::write_sample_project`，移除 Web 前提取为独立模块；删除 Preact/Axum 与 `--web`，补 1280×800 / 1024×768 原生窗口实机走查与高频刷新性能压测。

**canvat 框架需求**：canvat v0.7.0 已落地 BigText 布局缓存的有界 LRU（512 项），roxy-can 无需改动调用点；后续框架建议继续记在 canvat 仓库 `ROXY_CAN_UI_REQUIREMENTS.md`。

## 稳定性改进顺序

按实际使用中的影响排序，逐步处理：

已完成：**脚本节点 host input 持久缓存**（普通节点、FlexRay、SOME/IP 共用，按聚合计数增量更新）；**Messages 面板虚拟化**（消息块按展开/折叠高度累加，只渲染视口附近的行）；**上传流式落盘**（请求体分块写 `.part`，超限或失败删除，不整块进内存）；**超长录制首屏 seed 后台化**（超过约 200 万点时在工作线程抽稀，不阻塞核心回放）；**Trace 滚动/排序开销**（行键按对象缓存，未读计数改二分，不再每轮重建整表键）；**历史内存预算可调**（Setup → History memory，64 MB–64 GB，默认 1 GB，按浏览器保存，运行中调整立即生效）；**Fast 回放 Trace 限流**（每个 ring 每 250 ms 只折叠最近 2k 行，且仅 Trace 面板挂载时同步，停止后重新 seed 完整 ring）；**Analyze 后台索引**（停止状态也会轮询并发布结果，不再等到下一次 Start 才消失 Analyzing）；**Web 状态增量与懒计算**（静态段按修订号缓存为 JSON 片段，无变化轮询 304，隐藏标签页/面板不计算动态段，筛选树按轮询编译为谓词复用）；**Fast 回放流畅度**（隐藏 Trace 不接收增量帧和结束时的 50k seed，SignalChart 桶过期批量 splice，Stats 表按行虚拟化，Signal 历史追加不再整段拷贝，Workspace 不再被 UI-FPS 采样每 500 ms 重绘）；**易用性修补**（Write 面板显示最近 500 行并自动跟随；切换工程/新建样例/拖入工程/退出统一 Save-Discard-Cancel；Start 禁用原因常驻状态栏且 Play for/Go 自动启动；拖入 DBC/ARXML/FIBEX 后在 Buses 顶部保留绑定条；R/空工作区/Run mode 均可直接打开录制并立即播放，Replay setup 换源语义写清；Pages 管理器提示含 filters/recorders，Record 格与 Disconnected 空状态可直达对应设置；Run mode Simulation 与 Bus mode Local only / Real bus / Wire-free 文案和文档分开；命令/文件/导入失败留在可关闭错误条或弹窗内联，toast 只做成功/状态确认，命令错误可跳 Write；Values 行右键 Move up / Move down 与 Alt+↑/↓、Pages 模块行右键/Shift+F10 Assign filter；空工作区按 Open project / Open recording / Sample project / Add bus 排序并复用 recentLogs 列出最近录制，R 菜单同步 Recent recordings）。

待做：

- 暂无。新的实际使用问题再按影响排序补入。

## 能力缺口

- **Ethernet 实时口台架验证**：Npcap 收发已接；多口/时序、VLAN offload、驱动缺失与断线恢复仍需台架验证。
- **真实语料回归**：仍缺真实 CANoe 的以太网 BLF/PCAP 与 SOME/IP ARXML 语料；现有 BLF Ethernet 布局按 `vector_blf` 参考实现并用合成对象验证。
- **ARXML XSD 校验**：CP 4.2.2 精确 schema 仍待补；R23-11 已可用。
- **测试单元进 CI**：`--test --test-json` 已能输出 JSON/退出码；CI 尚未接。
- **Measurement Setup 数据路径**：Recorder 与全部观测页已支持命名 Filter、连接/断开和保存；真正上游 Filter 节点（多级/树级联）、Ethernet recorder 过滤仍待做。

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
- **CAN ARXML 静态物理值**：Generator 的 Static values 目前通过 DBC 编码；纯 CAN ARXML 模型还需要按当前 payload 解码/重编码后再开放。
- **派生信号高级数学**：已支持无状态函数（clamp / round / floor / ceil / sign / pow / log / log10 / exp / mod / atan2）、窗口函数（moving_avg / moving_min / moving_max / moving_rms / integral / slope，窗口按秒）、累计积分 `integral([signal])` 和一阶低通 `lowpass([signal], τ)`；窗口目前按每个输出点重新扫描源历史，长窗口/高采样率的增量聚合仍未实现；编辑器 Recompute 已能从已加载的源历史批量重建，但直接从尚未回放的录制文件离线扫描/计算仍未实现。
- **窄槽 SOME/IP 表**：`min-width: 620px` 在 Quad 布局的 1024 宽槽位仍会横向滚动；等真实语料确认哪些列可收进详情再减列。
- **旧 tag 的 Vector 语料**：当前 HEAD 的 FlexRay 测试语料已改为自造；旧 commit 与 tag（v0.17.x 的原始文件、v0.18–v0.48 的 gzip fixture）仍含 Vector demo，彻底清除需要重写历史并重打 tag。
