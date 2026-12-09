# 03：轮次与审批身份隔离

**What to build:** 重试创建全新确认周期，迟到的旧事件和审批回包不能改变新任务；超时或取消的确认不会残留，也不能批准同名的另一个节点。

**Blocked by:** 02：执行终态可信与首错收敛。

**Status:** source-verified；优先级 P0。节点 6 已在源码与自动化层关闭本项，原生系统验收仍单列于 07，不因本项勾选而视为交付。

**2026-12-08 局部进展：** [节点 3 / SPEC-017-R3l](../../progress/2026-12-08-03-hitl-reply-isolation.md)已验证同一卡的 success/false/reject/finally 隔离，3 项真红→绿、9/9 HITL store 测试；时钟 120→119→1→0、过期零 IPC、搜索往返和第二次显式决定均有状态层断言。该切片只覆盖前端单卡范围，当时的宿主/run 合同缺口由节点 6 关闭。

**2026-12-08 节点 6 收尾（[报告](../../progress/2026-12-08-06-run-identity.md)）：** 宿主为每次 run 生成 UUID 并以 `webview.label()` 为调用方身份，`resolve_hitl_step` 需四项全中才消费；共享 `PolicyGuard` 与 `hitl_active` flag 被 run 级 guard 和 broker 派生失焦保护取代；单 active run 以 `agent_run_busy` 拒绝第二次提交而不是排队，且每个 `spawn_blocking` 工具调用额外持有 lease。前端 [SPEC-017-R3m](../../specs/SPEC-017-production-ui-and-builtin-plugins.md) 把本地到期与回包投递失败归类为未确认告警，不再冒充宿主结论。

- [x] 先补规格，规定 run、node、approval identity 与在途提交行为；宿主和 renderer 共享同一关联合同。（SPEC-007-R7a / SPEC-011-R5c / SPEC-016-R6b / SPEC-017-R3m）
- [x] Enter/Run Again 不产生未受管的重叠执行；旧事件、旧 invoke 成功/失败回包不会清掉新确认卡。
- [x] 审批 IPC 延迟成功、返回 false、抛错以及 finally，均只影响仍有效的原确认；不能把 error/done 改回 streaming。
- [x] 超时和外层取消释放 broker 登记；使用登记身份校验，旧清理不得移除新登记。
- [x] 两个运行复用相同 node_id 时不会串线；重复提交批准、过期批准、Tier-2 session 批准被宿主拒绝。
- [x] 受控异步回归先红后绿；浏览器覆盖倒计时跳秒/过期、搜索返回和第二张确认卡，而不只检查初始文案。
- [x] IPC 类型、store、宿主测试及构建通过；原生系统验收另列于 07。
