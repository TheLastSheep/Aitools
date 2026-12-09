# 2026-12-08 · 节点 6：跨运行审批身份与宿主执行器所有权

**状态：源码实施与自动化验证完成，非原生应用验收。** 节点日期沿用 2026-12-08，实际执行为 2026-12-09 UTC。基线为 `387b0f9`（节点 5），分支 `codex/compat-gaps`。

## 范围与判定

本节点处理[任务 03](../design/agent-native-execution-issues/03-approval-identity.md)：一次运行的审批身份不能被下一次运行复用、串号或误消费；宿主必须能说清“这条批准属于哪个 run、哪个调用方、哪个节点”，并且只有在该 run 自己产生的 OS 效果落地后才算结束。前端合同同步补齐：本地过期或回包投递失败不能伪装成宿主结论。任意子进程终止、事务撤销、跨进程持久凭据、真实 MCP 客户端配置与原生应用验收仍不在范围内。

改动前的具体缺陷有三条，且互相独立：

- `HitlBroker` 早期实现按 node ID 键控 pending，同一节点名在两次运行中会命中同一登记；旧回包可以在新卡上生效。
- `AitoolsState` 只有一个共享 `PolicyGuard` 和一个手工 `hitl_active` flag。Tier-1 的“本次会话允许”因此跨 prompt、跨 webview 生效；兄弟节点事件会清掉仍在等待的审批保护，窗口可能在用户看清卡片前自动隐藏。
- 前端把“本地到期”和“resolve IPC 被拒绝”写成 `agentError` 终态，等于宣称宿主没有执行；实际这两种情况都不能证明宿主收到了什么。

## 规格先行

新增 [SPEC-007-R7a](../specs/SPEC-007-ai-agent-platform.md)、[SPEC-011-R5c](../specs/SPEC-011-agent-orchestration-and-memory.md)、[SPEC-016-R6b](../specs/SPEC-016-desktop-wiring-and-security.md)、[SPEC-017-R3m](../specs/SPEC-017-production-ui-and-builtin-plugins.md)，规定：

- run 由宿主生成随机 UUID；调用方身份只取注入的 `webview.label()`，永不来自 IPC 载荷。`execute_dag` / `execute_agent_prompt` 只接受宿主 run 句柄，不接受也不自造 run/approval 身份。
- 每次 suspension 登记一张单次卡，精确绑定 caller / run / node / risk tier / deadline 与一条 decision channel。resolve 必须四项全中才消费；重复、过期、接收端已关闭或任一身份错配返回 `false` 且不消费。Tier-2 的 `ApproveSession` 返回 `false` 且保留同节点的 `ApproveOnce`。登记与 run 所有权均为 RAII：超时、首错、兄弟 abort、外层 future drop 只释放自己那一张。
- 同时只允许一个桌面 agent run。第二个请求返回稳定的 `agent_run_busy`，不排队、不影响在途 run。每个 `spawn_blocking` 宿主工具调用额外持有一份 lease，最后一个持有者释放后槽位才空出。每次 run 新建 `PolicyGuard`，Tier-1 会话授权因此只覆盖该 run。失焦保护由 broker 的 live pending 集合派生，不再由事件回调置位 flag。
- prompt 事件通道载荷为 `{ run_id, event }`，prompt 结果回显同一 `run_id`。前端在第一个 await 之前同步取得提交票据，在途期间拒绝 Enter / Run Again；旧 run 的流事件、终值、拒绝与清理只能落在自己的票据上。本地到期或投递失败记为“未确认”告警而非终态失败；同节点的宿主成功可以结算该告警，但任何事件都不能复活已失败的一轮。到期文案不得声称动作没有发送或没有被批准。

## 实施

- [`crates/aitools-ai/src/approval.rs`](../../crates/aitools-ai/src/approval.rs)（新增 745 行）：`HitlBroker` / `HitlRun` / `HitlRegistration` 三层，approval ID 为随机 UUID，`resolve` 全身份匹配后单次消费，`has_pending` 顺带清理过期与已关闭通道。
- [`planner.rs`](../../crates/aitools-ai/src/planner.rs) 及 `planner_identity_tests.rs`：两个执行器改收 `&HitlRun`，`HitlSuspended` 增 `run_id` / `approval_id`，`AgentTurnResult` 回显 run。Tier-2 分支保留 `ApproveSession` 处理并写明它已是第二道闸门（broker 先拒），不是可达路径。
- [`crates/tauri-plugin-aitools/src/lib.rs`](../../crates/tauri-plugin-aitools/src/lib.rs)：`AgentRunSlots` + 不可 Clone 的 `AgentRunLease`（`Drop` 用 `try_update` 递减并 `debug_assert` 不超发）、共享接缝 `begin_agent_run(state, label)`、`AgentStreamMessage` 信封、`resolve_hitl_step(run_id, node_id, approval_id, resolution, webview, state)`、`is_focus_hide_suppressed()` 改由 broker 派生。删除共享 `policy_guard` 字段与 `hitl_active` flag。
- [`packages/renderer-svelte/src/stores/launcher.svelte.ts`](../../packages/renderer-svelte/src/stores/launcher.svelte.ts) 与 [`App.svelte`](../../packages/renderer-svelte/src/App.svelte)：新增 `uncertain` 状态与 `unsettledHitl` 记录、`hitlUncertainty` getter、`Unconfirmed` 状态徽标、`.inline-alert.warning` 横幅与诚实化到期文案；`completeAgentTurn` 有意不清告警（run 级 `completed` 不是节点级证据）。
- 桌面夹具 [`src-tauri/src/desktop_tests.rs`](../../src-tauri/src/desktop_tests.rs) 的失焦断言改为真实登记驱动（`begin_run` + `register` + `drop`），不再写手工 flag。

## 验证与审查

- 真实红测先行：broker 同名单覆盖与旧回包冒领 **2 项红**（[红](evidence/2026-12-08-approval-identity-red.txt)→ 修复后 approval 模块 [16/16](evidence/2026-12-08-approval-identity-green.txt)）；前端 run 绑定首轮 **17 项全红**（[红](evidence/2026-12-08-run-identity-renderer-red.txt)），随后本地拒绝后的退卡再补 **1 项红**（[红](evidence/2026-12-08-run-identity-settlement-red.txt)），修复后 crossrun 套件全绿。为证明断言有效做三次变异取证：planner 身份改坏（空 run、approval=node id）后 **4 项红**（[记录](evidence/2026-12-08-r5c-identity-mutation-red.txt)）；宿主去掉 broker 登记或改回共享 guard 后 **4 项红 + 一次 `SIGABRT`（“an agent run lease was dropped more times than it was held”）**（[记录](evidence/2026-12-08-r6b-host-mutation-red.txt)）；前端把未确认改回终态失败后 **4 项红**，把 App 的告警分支短路后浏览器夹具 **timed out waiting for unconfirmed notice**（[记录](evidence/2026-12-08-r3m-store-mutation-red.txt)）。所有变异均已还原并核对无残留。
- 门禁全绿：fmt、`clippy --workspace --all-targets -D warnings`、`RUSTDOCFLAGS='-D warnings' cargo doc`、`cargo test --workspace` 均 exit 0；56 个结果摘要合计 **507 passed / 0 failed / 0 ignored**（节点 4 基线 465）。其中 `tauri-plugin-aitools` 147、`aitools-ai` 52（含 16 项 `spec_007_r7a_*`、4 项 `spec_011_r5c_*`）、`src-tauri` 桌面 14。见 [Rust 门禁](evidence/2026-12-08-r6b-rust-gates.txt)。
- 前端：`node --test tests/*.test.ts` **77/77**（两个 HITL 套件 30 项，其中 7 项 `spec_017_r3m_*` 为本节点新增，4 项旧断言按新 SPEC 收紧）；`pnpm check` 0 errors / 0 warnings；`pnpm build` 成功；SDK `typecheck` exit 0；浏览器夹具 **4 runs / 3 explicit decisions** 通过，含新 `Unconfirmed` 可见状态被同节点宿主成功结算。见 [前端记录](evidence/2026-12-08-r6b-renderer.txt)、[夹具首次失败](evidence/2026-12-08-r3m-browser-initial-failure.txt)。
- 核心读数与静态审计不变：search **P50 946/972 µs、P99 1350/1405 µs**（预算 ≤5,000 µs，两次独立读数），LMDB 0/1 µs；golden replay **6/6** 零异常；plugin audit **11/11** 无 warning。见 [读数](evidence/2026-12-08-r6b-native-readings.txt)。
- 首轮宿主测试有 2 项失败，判定为**测试假设错**而非实现错，且未放宽断言：夹具把 `register()` 返回的临时值当场丢弃导致登记立即释放（改为绑定变量保留注册），以及 `AgentStreamEvent` 外部标签使 `wire["event"]["node_id"]` 恒为 null（与 `ipc.ts` 预览 mock 核对后改断 `{ run_id, event }` 形状）。新前端夹具最初挂起，原因是过期卡不再发 IPC 而等待了错误的 approval 索引，已改索引并给三条新测试加 5 秒超时，使其快速失败而非挂起。
- 已知取舍：`agent_run_busy` 让第二个请求直接失败而不排队，可用性优先于隐藏队列；lease 没有 TTL，但 `spawn_blocking` 闭包无论运行还是被丢弃都会释放持有者，因此不存在常驻泄漏路径（`spec_016_r6b_slot_stays_busy_while_a_blocking_holder_lives` 与 `..._dispatcher_releases_every_holder_once_the_dag_settles` 各覆盖一侧）。`has_pending()` 是同步快照而非预留，解析与到期可在其后立刻改变结果，这点写在方法文档里。run/approval ID 是内存中的关联值，不是凭据，进程重启不保留。

## 阻塞、交付边界与下一步

三项原生验收持续 **BLOCKED**，本轮未新增任何签名或 TCC 相关证据；最近一次复核仍为 **0 valid identities found**、TCC **未测量**（[签名证据](evidence/2026-12-08-native-signing-blocked.txt)）。不得写成“通过”，也不得写成“权限拒绝”。

- 签名 WebKit：需可用签名身份或可核验签名候选包、对应源码 commit/hash，以及受控桌面交互授权。
- 物理键盘 / IME：需同版本候选包、未锁屏且已授权的环境、真实物理输入与系统 IME；先记录真实 TCC 状态，由用户决定是否授权。
- wake / RSS：需同一候选包与标准环境下的冷/热 wake 延迟和 idle owned-process-group RSS 原始样本。核心查询 benchmark 不可替代，既有预算不变（wake P50 ≤8 ms / P99 ≤15 ms、selection copy ≤55 ms、idle RSS ≤45 MB）。

完整解阻条件见[任务 07](../design/agent-native-execution-issues/07-readonly-mvp-acceptance.md)。本节点未安装到 `/Applications`、未修改真实用户资料或 MCP 配置、未授予 TCC、未发布应用。源码级合同也不等于进程级取消：取消外层 future 只能证明不再等待，不能证明 OS 效果已停止。CI 仅在 main push / PR 触发，因此本分支普通推送不代表远端门禁已运行。

下一步为节点 7 收尾：全套验证复跑并入档真实计数、更新 SPEC-000 current checkpoint 与索引；三项原生验收继续 BLOCKED。
