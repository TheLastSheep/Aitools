# 03：轮次与审批身份隔离

**What to build:** 重试创建全新确认周期，迟到的旧事件和审批回包不能改变新任务；超时或取消的确认不会残留，也不能批准同名的另一个节点。

**Blocked by:** 02：执行终态可信与首错收敛。

**Status:** blocked；优先级 P0。前端确认卡回包切片已完成，整项仍依赖 02 及宿主/run 合同。

**2026-12-08 局部进展：** [节点 3 / SPEC-017-R3l](../../progress/2026-12-08-03-hitl-reply-isolation.md)已验证同一卡的 success/false/reject/finally 隔离，3 项真红→绿、9/9 HITL store 测试；时钟 120→119→1→0、过期零 IPC、搜索往返和第二次显式决定均有状态层断言。下面对应审批回包子项只在此前端范围 source-verified；未验证共享 run/approval identity、跨 run 污染、broker 清理或浏览器视觉跳秒，故不勾选整体验收。

- [ ] 先补规格，规定 run、node、approval identity 与在途提交行为；宿主和 renderer 共享同一关联合同。
- [ ] Enter/Run Again 不产生未受管的重叠执行；旧事件、旧 invoke 成功/失败回包不会清掉新确认卡。
- [ ] 审批 IPC 延迟成功、返回 false、抛错以及 finally，均只影响仍有效的原确认；不能把 error/done 改回 streaming。
- [ ] 超时和外层取消释放 broker 登记；使用登记身份校验，旧清理不得移除新登记。
- [ ] 两个运行复用相同 node_id 时不会串线；重复提交批准、过期批准、Tier-2 session 批准被宿主拒绝。
- [ ] 受控异步回归先红后绿；浏览器覆盖倒计时跳秒/过期、搜索返回和第二张确认卡，而不只检查初始文案。
- [ ] IPC 类型、store、宿主测试及构建通过；原生系统验收另列于 07。
