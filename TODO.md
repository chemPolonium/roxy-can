# TODO

只记**还没做**的事。已完成的能力见 `README.md` 与 `docs/usage.md`；定位与取舍见 `docs/product.md`；实现理由见 `docs/architecture.md`。

## 能力缺口

- **Ethernet 实时口台架验证**：Npcap 收发已接；多口/时序、VLAN offload、驱动缺失与断线恢复仍需台架验证。
- **真实语料回归**：仍缺真实 CANoe 的以太网 BLF/PCAP 与 SOME/IP ARXML 语料；现有 BLF Ethernet 布局按 `vector_blf` 参考实现并用合成对象验证。
- **ARXML XSD 校验**：CP 4.2.2 精确 schema 仍待补；R23-11 已可用。
- **测试单元进 CI**：`--test --test-json` 已能输出 JSON/退出码；CI 尚未接。
- **Measurement Setup 数据路径**：Recorder 与全部观测页已支持命名 Filter、连接/断开和保存；真正上游 Filter 节点（多级/树级联）、Ethernet recorder 过滤仍待做。

## 当前改进计划

按优先级推进，先修流程缺陷，再补能力：

1. **剩下的错误提示审计**：观测页与 Triggers/Recorder 的禁用原因已补；Panel 动作、剪贴板、导入解析等仍只靠 toast 的失败还要就近展示。
2. **剩余空状态统一**：Trace/Messages/Values/State/Rate/Bus load 已有 Start、Browse recordings 或 Add signals 动作；Spec 无违规与 SOME/IP 各 tab 仍只有提示文案，需要补对应的下一步动作。
3. **术语与死代码清理**：界面和文档统一 Values 行布局，删除旧 Monitor/Data、Tile/Row 说法和不再使用的样式。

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
- **窄槽 SOME/IP 表**：`min-width: 620px` 在 Quad 布局的 1024 宽槽位仍会横向滚动；等真实语料确认哪些列可收进详情再减列。
