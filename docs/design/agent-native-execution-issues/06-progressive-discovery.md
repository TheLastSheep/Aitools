# 06：渐进工具发现与描述固定

**What to build:** 工具增长后，Agent 可先搜索少量摘要、再取准确 schema 并调用同一真实工具；工具描述变化不会悄悄沿用之前的授权。

**Blocked by:** 04：可关联的本地执行收据；05：有界 stdio 入口与明确协议版本。

**Status:** 06a 已交付（节点 12，2026-12-09），06b 仍 blocked；优先级 P1，先做真实目录再谈 Token 优化。**06a 分页/发现合同**按 [SPEC-009-R3e](../../specs/SPEC-009-cli-mcp-skills-and-dsh.md) 落地并通过 [节点报告](../../progress/2026-12-09-12-r3e-pagination.md) 的 10 个用例（5 模块内 + 4 帧级 + 1 真实子进程锁步）与 10/10 单点变异致死验证；清单条目 [B12–B15](../../verification/mcp-external-agent-acceptance.md) 记录其验证级别（B15 多页遍历是 `source-only`，原因见下）。**06b 授权失效的端到端证明**仍被 04（需 04b 的宿主审计目录授权）阻塞，`notifications/tools/list_changed` 另需订阅通道——当前实现的 `capabilities.tools` 是空对象，既未声明 `listChanged` 也没有 `subscriptions/listen`，因此本票不声称支持变更通知。

- [ ] 搜索、描述、执行复用同一工具身份与真实 executor 清单；Top-K 仅是搜索结果，不冒充完整协议目录。
- [x] 小目录仍支持完整列举；大目录的分页/发现合同清晰，超过 12 个工具不会无说明地丢失工具。（节点 12：目录 ≤ 64 时 `nextCursor` 成员**不存在**；130 条目录切成 64/64/2 且无重复无遗漏；游标失效报 `stale_cursor` 而不是给一条合法的短页。多页遍历本身 `source-only`——`is_executable` 白名单使外部客户端无法驱动出第二页。）
- [ ] 描述/schema 版本固定到调用收据，工具被替换或描述改变后旧授权失效；同名跨来源不串线。（06a 已交付其中可独立的两半：`descriptor_version` 计算稳定且跨实现可比，目录身份进 `catalog_fingerprint`，同名跨来源由 `tool_id = source_tag + '\u{0}' + name` 隔开；"固定到调用收据 + 旧授权失效"属 06b，依赖 04 落盘。）
- [ ] schema 和描述仍视为不可信数据，不得提升权限或覆盖宿主规则；未知/撤销工具拒绝执行。
- [x] 使用固定测试目录验证可发现性、确定排序、描述变化与执行一致性。（三套固定夹具目录：帧级 fixture 指纹 `0964d40d90549b3d`、live 目录 `5fec203a9aedc4e6`、跨 5 个来源的 mixed 目录 `0875a910a3f15be0`，均由 python 独立实现先算出、再由 Rust 命中；"描述变化"这一项只到"指纹可见地变化"，不到"授权失效"。）
- [ ] 如报告 Token 或延迟收益，提供相同工具语料、相同客户端和可复算基线；无测量不写百分比。

## 最小可行设计（节点 11 补，2026-12-09）

本票仍 `blocked`，但阻塞点与原描述不同：不是"分页合同没设计"，而是它的一条验收（描述变化使旧授权失效）依赖 [04](04-execution-receipt.md) 的 `descriptor_version` 落进收据。把合同先钉死后，06a 只依赖已完成的 01/05，可独立实现；06b 继续被 04 阻塞。

### 分页与发现合同（对齐 MCP 2026-07-28 实际字段）

`tools/list` 的官方形态是 `params.cursor?` → `result.{tools, nextCursor?, resultType, ttlMs, cacheScope}`（[schema](https://modelcontextprotocol.io/specification/2026-07-28/schema)、[server/tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)），节点 9/10 已在 `server/discover` 结果上落实三者；`tools/list` 在节点 12 之前只有 `tools`。据此分页只用协议自带的 `cursor` / `nextCursor`，不新造 `search`/`page` 私有字段：

- **小目录仍完整列举。** 目录 ≤ 页大小时 `nextCursor` 缺席，行为与今天一致；这条防止"为了展示分页而给三个工具也发游标"。
- **页大小上界 64**，与单帧 1 MiB 守卫一起构成双重上界：先按条数切页，再断言整帧不超预算；两者任一先触发都算实现正确，但错误形态不同（超限是协议错误，不是静默丢工具）。
- **游标不透明且带目录指纹。** `cursor = base64url(offset ‖ catalog_fingerprint[0..8])`；`catalog_fingerprint` = 有序 `(tool_id, descriptor_version)` 列表的 sha256。指纹不符 → `-32602` 且 `data.reason = "stale_cursor"`，绝不当"从头开始"重新发一页——那会让客户端以为目录更大。
- **确定排序（实现时收敛为单一字典序键）。** 设计稿原写 `(source_rank, name)`，实现改为直接按 `tool_id = source_tag + '\u{0}' + name` 字典序排：`'\u{0}'` 比任何合法姓名字节都小，所以"先按来源、再按名字"是同一顺序的自然结果，却不引入一张需要长期维护的数字秩表，也不依赖 `ToolRegistry` 的内部迭代序或 `TEXT_TOOLS` 数组序。代价已写进清单 B1 注记：当前 live 目录只有单来源 3 工具，声明序恰好等于标识序，因此该性质只在模块内用例与 mixed 夹具上可证（变异 M1 只杀到模块内）。
- **`tools` 永远是协议目录。** Top-K 搜索仍是宿主内部能力，不进 `tools/list`；这条是 01 既有规则的延续，本票不放宽。

### 描述固定与授权失效

`descriptor_version = sha256(canonical_json({description, inputSchema, name}))` 截 16 hex，设计上出现在三处：目录项的 `_meta`、调用入口的期望值、以及 04 的收据 `tool.descriptor_version`。**节点 12 只落第一处的聚合形态**——线上发布的是整目录的 `catalog_fingerprint`（`result._meta["io.aitools/catalogFingerprint"]`），每工具版本仍留在接缝之内，因为把版本钉在协议面上需要 04 的收据合同来消费它，否则等于制造一个没有消费者的上线面。判定规则只有一条：**授权绑定的是 `(tool_id, descriptor_version)`，不是 `tool_id`**。描述或 schema 变了，旧审批即失效并需重新确认；同名换实现同样失效，因为 `descriptor_version` 必然变。时间戳不参与判定。

`schema` 与 `description` 继续按不可信数据处理：不参与宿主规则决策、不得提权，未知或已撤销工具直接 `refused`（`refused` 与 `failed` 的语义区别由 04 定义）。

### `list_changed` 的边界

2026-07-28 的 `notifications/tools/list_changed` 需要 `listChanged` 能力 **且** 客户端通过 `subscriptions/listen` 的 `toolsListChanged` 过滤器订阅才投递。当前实现既没有声明该能力也没有订阅通道，因此本票把它明确排除在 06a 之外：没有订阅面却发通知，或反过来在清单里写"支持变更通知"，都是未经请求的能力声明。06b 再决定是否连同 04b 一起做。

### Token / 延迟收益

第 6 项按原样保留为"无测量不写百分比"。若要做，最小可比条件是：同一工具语料（固定条数与平均描述长度）、同一客户端脚本、同一棵树跑 A/B（完整列举 vs 分页 + `ttlMs` 缓存），报告每轮的字面字节数而不是估算值。本轮没有做这个测量，所以任何收益数字都不写在票里。

### 拆段与测试入口

- **06a（已完成，节点 12）：** 页大小上界 64、`nextCursor` 出现/缺席条件、游标指纹校验与 `stale_cursor`/`invalid_cursor`/`out_of_range_cursor`、确定排序、跨来源同名不串线、`descriptor_version` 计算稳定性（canonical JSON，且与 python 独立实现对齐）。先红后绿：红 4/5（`mcp.rs` 当时仍是 HEAD 的 `26d0480e…`），绿 10/10；证据 [red](../../progress/evidence/2026-12-09-12-r3e-red.txt) · [green](../../progress/evidence/2026-12-09-12-r3e-green.txt) · [mutations](../../progress/evidence/2026-12-09-12-r3e-mutations.txt) · [gate](../../progress/evidence/2026-12-09-12-r3e-validation.txt)。
- **06b（仍 BLOCKED）：** "描述变化 ⇒ 旧授权失效"的端到端证明与撤销语义，需 04 的收据落盘（04b 需宿主审计目录授权）；`list_changed` 需先有订阅通道。解阻条件写在 [04](04-execution-receipt.md) 的 04b 小节。

## 节点 12 交付后的剩余边界（2026-12-09）

- **未做也做不了的一半：** 多页遍历无法从公共/子进程接缝驱动——`is_executable` 只放行 `TEXT_TOOLS`，live 目录就是 3 个工具。因此 B15 标 `source-only`，遍历完整性只在模块内用例里由**服务器签发的**游标重放证明（不用被测逻辑现算游标，否则等于拿实现断言实现）。
- **`list_changed` 依旧排除在外。** 理由见上节；本节点没有顺便声明 `listChanged` 能力，也没有加订阅面。
- **页上限不是帧保证。** 64 只是规模闸；一页若序列化超过 `MAX_FRAME_BYTES`，仍走既有 `-32603` 有界错误路径，不是把页切小后静默重试。
- **06b 的输入已经备齐。** 收据需要的 `(tool_id, descriptor_version)` 语义与 `catalog_fingerprint` 都已有实现与夹具；06b 待 04 的收据落盘（04a 定义目录与保留策略，04b 需宿主审计目录授权）后即可接上。
