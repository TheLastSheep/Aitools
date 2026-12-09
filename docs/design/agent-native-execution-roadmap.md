# Agent 原生执行底座：进度 Review 与后续目标

日期：2026-12-08。以下第 1–7 节保留首次 Review 时点的范围和证据：`codex/compat-gaps` 当时的工作区、尚未提交的 R3j/R3k，以及用户提供的《Agent 原生友好的 Rust 开源跨平台桌面工具箱（Open-Core）深度调研与创业补充方案》。这次 Review 是工程进度与方向对齐，不是全仓安全审计、市场尽调或上线验收。

**后续进度入口：** 用户随后授权分节点推进、提交并推送，R3j/R3k 与 MCP 已分别归档为 `d845edd`、`8022d68`；原两项稳定失败已在[节点 1a](../progress/2026-12-08-01a-tray-fixture.md)和[节点 1b](../progress/2026-12-08-01b-node-compat-fixtures.md)修复测试夹具。[节点 3](../progress/2026-12-08-03-hitl-reply-isolation.md)随后完成第 3 节问题 5 的前端确认卡回包隔离切片（R3l，3 项真红→绿，HITL 9/9、renderer 56/56）；[节点 5](../progress/2026-12-08-05-dag-terminal.md)完成 DAG 首错收敛与桌面真实只读 executor（任务 02）；[节点 6](../progress/2026-12-08-06-run-identity.md)随后关闭任务 03 的源码范围——宿主生成并校验 run/node/approval 身份、单 active run 与 `spawn_blocking` lease、前端信封绑定和未确认态（Rust 507/507、renderer 77/77）。[节点 8](../progress/2026-12-09-08-r3j-deadline.md)另按规格反向核对 SPEC-017-R3j，删掉渲染端未经认可的 `Math.min(timeoutMs, 300_000)` 期限缩短并补 3 项回归（renderer 77 → 80，Rust 未改）。[节点 9](../progress/2026-12-09-09-r3b-stdio-framing.md)完成任务 05：stdio 有界帧与 2026-07-28/2025-11-25 双版本合同（CLI 130 → 148，10 项变异全部致死）。[节点 10](../progress/2026-12-09-10-r3c-acceptance.md)把任务 05 的验收面变成可执行清单：[外部 Agent MCP 接入验收清单](../verification/mcp-external-agent-acceptance.md)（**29 automated / 4 source-only / 9 blocked**）加 5 个一请求一回答的锁步用例（CLI 148 → 153、工作区 **530/0/0**，`mcp.rs` 未改一个字节）。第三方客户端联调仍 `blocked`，解阻条件写在清单 §6。[节点 11](../progress/2026-12-09-11-r3d-transport-refusal.md)随后复核 `--transport http` 的失败提示，结论是不明确，并按 SPEC-009-R3d 把拒绝移入参数解析期：非 `stdio` 值现在 exit 2、`stdout` 零字节、错误与帮助都给出 `[possible values: stdio]`，帮助里写明 `http` 是 roadmap（CLI 153 → 159、工作区 **536/0/0**、6 处变异全致死；`mcp.rs` 仍未改，HTTP 也未实现）。任务 03 的勾选只代表 source-verified，原生验收仍属任务 07。以[节点索引](../progress/README.md)查询最新验证，不把下文历史未完成状态或旧测量当作当前结果。

## 1. 结论：可以继续开发，不能宣称治理闭环已完成

现有项目不需要推倒重写：桌面启动器、兼容运行时、纯 Rust 工具、工具注册与策略分级均已有可复用基础。调研中最值得采用的方向是“为外部 Agent 提供可信的本地执行能力”，而不是继续扩大通用聊天/自主规划能力。

但原先的“UI 确认生命周期完成”“MCP 已实现”口径过宽。R3j/R3k 只覆盖了部分正常与失败路径，并发与迟到回包仍有阻塞；原 MCP 仅返回执行成功文案而没有执行。本轮先完成 MCP 的真实纯工具闭环，并纠正规格中的验证声明。后续顺序是：**执行与审批正确性 → 审计收据 → 协议与发现 → 外部客户端验收**。

本轮未提交、推送、发布、安装应用或修改真实 MCP 客户端配置；没有改动已安装插件、用户资料或凭据。

## 2. 进度与证据边界

| 能力 | 真实进度 | 还不能声称什么 |
| --- | --- | --- |
| 桌面 UI / 搜索 / 插件上下文 | 有源测试和分项 macOS 原生验收；保留现有 UI 资产 | 不代表当前 Agent 交互已在签名包中完成验收，也不是三平台兼容结论 |
| R3j/R3k 审批与失败时间线 | 有宿主超时字段、终态事件、确认卡、失败展示和重试入口；旧 renderer 52 测试及模拟 IPC 浏览器流程通过 | 没有验证重叠轮次、迟到审批、同批已完成结果保留；不能称竞态安全或可靠系统取消 |
| PolicyGuard / ToolRegistry | 有风险分级、会话策略和 Top-K 提示选择 | Top-K 不等于协议目录；客户端自报批准不是可信授权 |
| MCP stdio | 本轮接通 JSON 格式化、Base64 编码/解码，目录与执行匹配 | 不是完整 2026 协议、HTTP、外部服务器托管、已安装插件执行或桌面授权桥 |
| 纯工具库 | 可直接复用 I/O-free toolkit，本轮经真实 CLI 调用 | 不需要先换 GUI 或存储；纯函数成功不证明其他宿主工具真实执行 |
| 外部 MCP / 回滚 / 审计 | 已有配置解析、迁移域回滚和诊断日志等局部能力 | 配置不等于连接生命周期；迁移回滚不等于任意工具 undo；日志不等于每次调用收据 |
| 性能 | 已存 macOS 基线包含 wake P50/P99 27.322/38.635 ms、主进程 idle RSS 108,880/122,256 KiB，未达对应预算 | 本轮未重新测量，不能将这些旧样本归到新包，也不能宣称轻量化目标已完成 |

不输出笼统完成百分比：功能存在、源测试通过、协议集成通过、原生验收、用户接受是不同层级。

## 3. Review 发现与处置

行号以本轮审查工作区为准。DAG/UI 项经过两路只读审查与主线程源码核对；尚未添加对应并发回归，因此以下区分静态缺陷判断和已运行复现。

1. **blocking，已修复本轮 MCP 范围：客户端自报授权和假成功。** 原 `handle_mcp_request` 读取 `params.approved`，PolicyGuard 放行后只返回 `Executed ...`；目录还误用提示词 Top-K。5 个新增测试已在旧实现上实际失败。现在迁入[独立 MCP 模块](../../crates/aitools-cli/src/mcp.rs)，拒绝自报授权，只公布三个真实 executor；未接线能力失败关闭。桌面宿主另有占位路径，不因本修复而自动关闭。
2. **blocking，待修复：同批成功结果被丢弃。** [planner.rs:260–268](../../crates/aitools-ai/src/planner.rs#L260) 在 HITL 拒绝后 abort/drain，但忽略 drain 中已经完成的结果，随后把这些节点误记失败。应统一收集收尾结果，仅标记真正未完成的任务。验收必须用受控通道先证明兄弟任务已完成，再拒绝审批，不能以跨批测试替代。
3. **blocking，待修复：普通失败无法及时收敛。** [planner.rs:276–299](../../crates/aitools-ai/src/planner.rs#L276) 遇错误后继续等整批，如果兄弟任务永久 Pending，就永远到不了 abort 和失败事件。应首错停止调度、保留已完成结果并有界收尾，测试“立即 Err + 永久 Pending”。
4. **blocking，待修复：旧轮次污染新轮次。** [launcher.svelte.ts:1001–1043](../../packages/renderer-svelte/src/stores/launcher.svelte.ts#L1001) 没有在途提交守卫或事件代际隔离；[审批 broker:100–117](../../crates/aitools-ai/src/planner.rs#L100) 仅按 node_id 索引。需要宿主 run/approval identity 与 renderer 生命周期共同约束，不能只在 UI 隐藏按钮。
5. **blocking，待修复：审批回包覆盖终态。** [launcher.svelte.ts:1127–1145](../../packages/renderer-svelte/src/stores/launcher.svelte.ts#L1127) 的迟到批准回包会把 error/done 改回 streaming；旧 catch/finally 也可影响新决策。应只修改仍属于原 run 和原确认卡的状态，补延迟 resolve/reject 回归。
6. **blocking，待修复：桌面宿主仍有成功占位。** [宿主分派:833](../../crates/tauri-plugin-aitools/src/lib.rs#L833) 的默认分支仍返回 `executed`，不能据此宣称所有注册工具已接线。列入下一切片，与真实 executor 清单对齐；当前 MCP 修复没有改变这一条路径。
7. **should-fix，待修复：清理与取消边界。** 超时/外层取消会遗留 broker sender；应采用绑定登记身份的清理，避免旧清理删除新登记。宿主 shell 同步等待输出，abort future 不等于终止进程或撤销副作用；在进程级治理到位前不得扩展这类工具的安全承诺。
8. **should-fix，已修正文档口径。** SPEC-017 的“red-by-construction”不是实际先红后绿证据；浏览器仅检查初始倒计时、拒绝/禁用、失败文本、保留文本和第二轮提交，不覆盖跳秒/过期、搜索返回或第二张确认卡。SPEC-013 的整体完成声明也已收窄。

## 4. 调研建议：采用、验证后采用、暂不采用

### 立即采用

- 将外部 Agent 视为调用方，本地工具箱负责真实执行、能力边界、授权、失败反馈和可核验结果。桌面 UI 继续承担可见控制与审批，不另造通用聊天产品。
- 用现有纯工具走通一条协议调用链，再引入收据；不以继续新增一批工具描述代替真实 executor。
- 能力不支持就明确失败。分开呈现“未执行”“失败”“取消已请求”“副作用状态未知”，不要把所有情况都显示为已撤销。

### 先做证据，再作技术/产品承诺

- **MCP 版本：** 已通过官方 versioning 核实当前版本为 2026-07-28，采用每请求版本信息及 server/discover，并描述旧握手兼容。节点 8 之后的[节点 9](../progress/2026-12-09-09-r3b-stdio-framing.md)按 SPEC-009-R3b 落实该迁移：stdio 适配层同时支持 2026-07-28 与 2025-11-25，每请求 `_meta` 版本、`server/discover`、`-32022` 不支持版本、旧握手替代版本、1 MiB 帧上限与坏帧恢复均有针对性测试（CLI 130 → 148）。节点 10 的 SPEC-009-R3c 进一步把 `server/discover` 写成客户端可照抄的接入顺序：探测帧必须自带 `params._meta` 的两个键（裸帧属旧代际，只回 `-32601`），版本不被支持时 `-32022` 会直接给出 `data.supported`；清单同时用实测声明可达性——单条合法 `tools/call` 的结果文本峰值 163,837 字节（256 KiB 预算的 0.625）、整帧 426,202 字节（1 MiB 的 0.406），所以结果截断与 `-32603` 帧守卫在当前三工具目录下属于 `source-only`，不算客户端已验证。节点 11 的 SPEC-009-R3d 处理的是传输选择的**失败面**：原先 `main` 在解析后用运行时分支返回 `Error: "unsupported transport 'http'; use stdio"`（exit 1），既没给出可接受集合，也没区分"没实现"与"拼错"，而 R3 标题面却写着 `--transport <stdio|http>`；现在接受集合由 `value_parser` 唯一决定，非法值在解析期就是用法错误（exit 2、`stdout` 零字节、`--help` 同时给出 `[possible values: stdio]` 与 http 缺席的说明），接受/拒绝集合本身没有变化。HTTP/Streamable HTTP 仍未实现，也不在此票范围。
- **渐进发现：** 先对同一真实工具目录实现搜索/按需取 schema；需要稳定工具身份和变更检测。工具数只有三个时完整列表即可。不得用 `tools/list` 静默 Top-K 冒充发现优化；Token 节省量用相同语料、相同客户端实测节点 12 按 [SPEC-009-R3e](../specs/SPEC-009-cli-mcp-skills-and-dsh.md) 落实了这条的 06a 一半：`tools/list` 现在是协议自带分页（`params.cursor` → `nextCursor`）、按 `tool_id` 确定排序、每页 64、游标内嵌目录指纹因而会过期，并公布 `io.aitools/catalogFingerprint`（[节点报告](../progress/2026-12-09-12-r3e-pagination.md)、清单 B12–B15）。**未落实的两半仍然不承诺：** "搜索/按需取 schema" 的 Top-K 侧仍是宿主内部能力、没有客户端实测的 Token 数字；"变更检测 → 旧授权失效" 依赖 04 的收据落盘（06b）。多页遍历目前是 `source-only`——外部客户端驱动不出第二页。
- **隔离与进程管理：** 后续先限单平台、受管理进程及明确资源边界。现有 Wasm 配额不代表任意本机进程沙盒。
- **可逆写：** 只考虑工作区内受控文件变更的 preview/apply/undo；必须有前置状态、冲突检查和崩溃恢复。任意 shell、已发送消息或远端操作不在可撤销承诺中。
- **Open-Core 与商业化：** 作为定位假设，先验证外部 Agent 使用者的高频问题。竞品收入、价格、融资、Token 节省及付费概率不作为工程验收事实；附件没有可直接追溯的来源 URL，本轮未补做完整商业尽调。

### 暂不做

不更换当前 UI 或 LMDB，不全盘迁库，不先拆 daemon，不一次性交付三平台沙盒、外部网关、任意 undo 和企业后台；不修改许可证，不绕过上游授权/DRM，不把市场描述当作兼容承诺。

## 5. 后续目标、依赖与门禁

### 目标 A：让“发生了什么”可信（最高优先级）

- [01 真实纯工具 MCP 闭环](agent-native-execution-issues/01-truthful-mcp.md)：**本轮源实现与真实 CLI 验证完成**。
- [02 执行终态与失败收敛](agent-native-execution-issues/02-execution-terminal.md)：下一项，阻塞依赖无。保留同批成功、首错停止、关闭桌面成功占位；不宣称系统进程已被杀掉。
- [03 轮次和审批身份隔离](agent-native-execution-issues/03-approval-identity.md)：依赖 02。修复重叠提交、迟到事件/回包、过期 waiter 和节点重名串线。

门禁：所有已知 blocking 回归必须先复现后通过；旧任务不得影响新任务；每个启动节点有唯一可信终态，未知副作用必须可见。此前未通过门禁时不扩大高风险工具面。

### 目标 B：让外部 Agent 能发现、调用、核验（只读 MVP）

- [04 本地调用收据](agent-native-execution-issues/04-execution-receipt.md)：依赖 01/02/03。同一 run/call 的工具身份、策略决策、实际执行结果与脱敏证据可关联；日志和收据职责分开。
- [05 有界协议入口及版本兼容](agent-native-execution-issues/05-protocol-boundary.md)：依赖 01，可与 02/03 并行。明确旧/新版本合同、消息上限、非法帧恢复和退出行为。仍先 stdio，不借此扩成全协议/HTTP工程。
- [06 渐进发现与描述固定](agent-native-execution-issues/06-progressive-discovery.md)：依赖 04/05。搜索 → 描述 → 调用必须绑定同一真实工具，描述变化后不能沿用旧批准；保留协议目录完整性。
- [07 两个外部客户端与 macOS 原生验收](agent-native-execution-issues/07-readonly-mvp-acceptance.md)：依赖 02–06。先选择两种实际可用客户端，记录版本、隔离配置和原始请求响应；桌面竞态复现覆盖原生路径。

门禁：三项真实工具全部经两个客户端调用；协议错误与业务错误均可恢复；无占位成功、无客户端自授权；每次执行可关联收据。性能和平台支持分别报告，不挪用源码测试作为性能证明。

### 目标 C：在只读 MVP 被实际使用后，再扩展高风险能力

后续候选是受管理进程、有限文件事务、真实外部 MCP 生命周期和凭据注入；尚未作为本轮实施承诺。进入前先明确威胁模型、资源上限、真实取消/退出证明、凭据不可观察性，以及每个平台拒绝哪些能力。先收集目标用户的重复使用任务和失败案例，再判断是否有付费治理场景，不预设收入目标。

## 6. 本轮落地与验证

实现条款：[SPEC-009-R3a](../../docs/specs/SPEC-009-cli-mcp-skills-and-dsh.md)。代码：[mcp.rs](../../crates/aitools-cli/src/mcp.rs)；回归：[mcp_execution.rs](../../crates/aitools-cli/tests/mcp_execution.rs)。只新增本地 toolkit 依赖，没有升级外部依赖版本；原有 CLI 公共函数路径通过 reexport 保留。

- 真实工具：`text.json_format`、`text.base64_encode`、`text.base64_decode`。输入只能含一个 `input` 字符串；64 KiB UTF-8 输入、256 KiB UTF-8 结果上限，拒绝而不截断。结果上限不是整个 JSON-RPC frame 的内存上限。
- 成功和工具错误都有文本内容及结构化数据；未知工具/无效 name/非对象 arguments 返回协议 invalid-params。通知不响应；业务错误后同一进程仍可接收后续正常调用。
- `params.approved` 不授予权限；即使宿主会话已批准，没有 executor 仍报 `unsupported_capability`。真实 stdio 目录不暴露尚未接线的 OS 工具。

| 验证 | 结果与边界 |
| --- | --- |
| 新增 MCP 测试，旧 runtime | **0/5 通过、5/5 失败**，均为行为断言，不是缺符号编译失败；观察到 `Executed os.clipboard.write` 假成功及无关 Top-K 目录 |
| 相同 MCP 测试，修复后 | **5/5 通过**，包含真实 CLI 子进程的 initialize/list/call，不只是直接调用处理函数 |
| CLI + toolkit 全测试，`--all-features` | **143/143 通过**（CLI 125、toolkit 18）；覆盖现有导入/迁移等回归，不对真实用户目录执行迁移 |
| 最终 workspace fmt / strict Clippy、git diff --check；CLI rustdoc | 全部通过；保留既有 manifest warnings，没有新增外部库版本变化 |
| 本轮审查前 workspace fmt / strict Clippy、AI tests | 通过，AI **29/29**；这些绿测未覆盖本次发现的 DAG 竞态 |
| 独立只读复核新 MCP 实现 | standards pass 未发现 blocking / should-fix；不等于完整协议一致性或安全认证 |
| 原有 workspace / renderer 结果 | 上一切片为 Rust **453 通过 / 2 失败**、renderer **52 通过**；本轮没有重跑全量 workspace 或 renderer，不将旧证据写成新验证 |

原有两项失败是 `spec_016_r7_tray_quit_signals_only_the_verified_owner` 和 `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node`，当时尚未解决；两项已在节点 1a / 1b 修复夹具，并在[节点 7 的提交态复跑](../progress/2026-12-08-07-final-validation.md)（`50f6ef3`，507/0/0）中再次确认为 `ok`。当前仍没有签名原生 Agent 流程、Windows/Linux、新协议完整一致性、真实子进程取消、审计收据、事务回滚或性能达标的新增证据。

## 7. 资料与核实范围

- 用户提供的调研文本：本地附件 `abc97d6e-907d-420f-bd3d-134520c0bcec.txt`，用于方向输入，不自动作为可证实事实。
- [MCP 官方版本规则](https://modelcontextprotocol.io/specification/versioning)：2026-07-28 及旧协议兼容方向的依据。
- [MCP 2025-11-25 tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)、[schema](https://modelcontextprotocol.io/specification/2025-11-25/schema)：本轮 content/structuredContent、工具级错误与协议级错误的依据。
- [SPEC-013](../../docs/specs/SPEC-013-bidirectional-mcp-skills-and-dsh.md)、[SPEC-017](../../docs/specs/SPEC-017-production-ui-and-builtin-plugins.md)：已纠正过宽的验证声明，未降低需求。
- [已存原生性能与验收记录](../../docs/verification/ztools-replacement.md)：仅作为历史基线，本轮不更新测量结果。
