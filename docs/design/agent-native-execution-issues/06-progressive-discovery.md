# 06：渐进工具发现与描述固定

**What to build:** 工具增长后，Agent 可先搜索少量摘要、再取准确 schema 并调用同一真实工具；工具描述变化不会悄悄沿用之前的授权。

**Blocked by:** 04：可关联的本地执行收据；05：有界 stdio 入口与明确协议版本。

**Status:** blocked（分两段后收窄）；优先级 P1，先做真实目录再谈 Token 优化。**06a 分页/发现合同**只依赖 01+05，设计已在下方给出，不再被"合同未定"阻塞，实现尚未排期；**06b 授权失效的端到端证明**仍被 04（需 04b 的宿主审计目录授权）阻塞，`notifications/tools/list_changed` 另需订阅通道——当前实现的 `capabilities.tools` 是空对象，既未声明 `listChanged` 也没有 `subscriptions/listen`，因此本票不声称支持变更通知。

- [ ] 搜索、描述、执行复用同一工具身份与真实 executor 清单；Top-K 仅是搜索结果，不冒充完整协议目录。
- [ ] 小目录仍支持完整列举；大目录的分页/发现合同清晰，超过 12 个工具不会无说明地丢失工具。
- [ ] 描述/schema 版本固定到调用收据，工具被替换或描述改变后旧授权失效；同名跨来源不串线。
- [ ] schema 和描述仍视为不可信数据，不得提升权限或覆盖宿主规则；未知/撤销工具拒绝执行。
- [ ] 使用固定测试目录验证可发现性、确定排序、描述变化与执行一致性。
- [ ] 如报告 Token 或延迟收益，提供相同工具语料、相同客户端和可复算基线；无测量不写百分比。

## 最小可行设计（节点 11 补，2026-12-09）

本票仍 `blocked`，但阻塞点与原描述不同：不是"分页合同没设计"，而是它的一条验收（描述变化使旧授权失效）依赖 [04](04-execution-receipt.md) 的 `descriptor_version` 落进收据。把合同先钉死后，06a 只依赖已完成的 01/05，可独立实现；06b 继续被 04 阻塞。

### 分页与发现合同（对齐 MCP 2026-07-28 实际字段）

`tools/list` 的官方形态是 `params.cursor?` → `result.{tools, nextCursor?, resultType, ttlMs, cacheScope}`（[schema](https://modelcontextprotocol.io/specification/2026-07-28/schema)、[server/tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)），节点 9/10 已把 `resultType` / `ttlMs` / `cacheScope` 落实。因此分页只用协议自带的 `cursor` / `nextCursor`，不新造 `search`/`page` 私有字段：

- **小目录仍完整列举。** 目录 ≤ 页大小时 `nextCursor` 缺席，行为与今天一致；这条防止"为了展示分页而给三个工具也发游标"。
- **页大小上界 64**，与单帧 1 MiB 守卫一起构成双重上界：先按条数切页，再断言整帧不超预算；两者任一先触发都算实现正确，但错误形态不同（超限是协议错误，不是静默丢工具）。
- **游标不透明且带目录指纹。** `cursor = base64url(offset ‖ catalog_fingerprint[0..8])`；`catalog_fingerprint` = 有序 `(tool_id, descriptor_version)` 列表的 sha256。指纹不符 → `-32602` 且 `data.reason = "stale_cursor"`，绝不当"从头开始"重新发一页——那会让客户端以为目录更大。
- **确定排序。** `(source_rank, name)`，同名跨来源时 `tool_id = source + '\0' + name` 保证不串线；排序输入里不出现时间或哈希表迭代序。
- **`tools` 永远是协议目录。** Top-K 搜索仍是宿主内部能力，不进 `tools/list`；这条是 01 既有规则的延续，本票不放宽。

### 描述固定与授权失效

`descriptor_version = sha256(canonical_json({name, description, inputSchema}))` 截 16 hex，同时出现在三处：目录项的 `_meta`、调用入口的期望值、以及 04 的收据 `tool.descriptor_version`。判定规则只有一条：**授权绑定的是 `(tool_id, descriptor_version)`，不是 `tool_id`**。描述或 schema 变了，旧审批即失效并需重新确认；同名换实现同样失效，因为 `descriptor_version` 必然变。时间戳不参与判定。

`schema` 与 `description` 继续按不可信数据处理：不参与宿主规则决策、不得提权，未知或已撤销工具直接 `refused`（`refused` 与 `failed` 的语义区别由 04 定义）。

### `list_changed` 的边界

2026-07-28 的 `notifications/tools/list_changed` 需要 `listChanged` 能力 **且** 客户端通过 `subscriptions/listen` 的 `toolsListChanged` 过滤器订阅才投递。当前实现既没有声明该能力也没有订阅通道，因此本票把它明确排除在 06a 之外：没有订阅面却发通知，或反过来在清单里写"支持变更通知"，都是未经请求的能力声明。06b 再决定是否连同 04b 一起做。

### Token / 延迟收益

第 6 项按原样保留为"无测量不写百分比"。若要做，最小可比条件是：同一工具语料（固定条数与平均描述长度）、同一客户端脚本、同一棵树跑 A/B（完整列举 vs 分页 + `ttlMs` 缓存），报告每轮的字面字节数而不是估算值。本轮没有做这个测量，所以任何收益数字都不写在票里。

### 拆段与测试入口

- **06a（依赖已满足：01 + 05）：** 页大小上界、`nextCursor` 出现/缺席条件、游标指纹校验与 `stale_cursor`、确定排序、跨来源同名不串线、`descriptor_version` 计算稳定性（canonical JSON 单测）。可在 `aitools-cli` 的锁步用例里先红后绿，全部走隔离目录与固定夹具。
- **06b（仍 BLOCKED）：** "描述变化 ⇒ 旧授权失效"的端到端证明与撤销语义，需 04 的收据落盘（04b 需宿主审计目录授权）；`list_changed` 需先有订阅通道。解阻条件写在 [04](04-execution-receipt.md) 的 04b 小节。
