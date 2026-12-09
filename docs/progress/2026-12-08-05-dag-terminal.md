# 2026-12-08 · 节点 5：DAG 首错收敛与桌面执行真实性

**状态：源码实施与自动化验证完成，非原生应用验收。** 节点日期沿用 2026-12-08，实际执行为 2026-12-09 UTC。基线为 `97d9b08`，分支 `codex/compat-gaps`。

## 范围与判定

本节点处理任务 02，不包含跨运行审批身份（下一节点）、任意子进程终止、事务撤销、MCP 协议升级或原生应用验收。

此前实现存在三条不同的错误路径：审批等待发生在节点调度循环中，不能同时消费兄弟错误；普通错误被累计后继续等待整批，永久 Pending 使首错不能返回；拒绝后的 abort/drain 忽略成功结果，导致同批已完成工作被误记失败。以真实受控回归区别这些路径，不用跨批成功测试替代同批证据。

规格先行：新增 [SPEC-011-R5a/R5b](../specs/SPEC-011-agent-orchestration-and-memory.md) 与 [SPEC-016-R6a](../specs/SPEC-016-desktop-wiring-and-security.md)，规定：

- 锁存调度器首次观察到的错误；等待审批时仍消费兄弟结果，失败后不再调度新节点。
- 已收集及收尾时取得的成功输出保留在事件流；每个启动节点只有一个终态。返回 `Err` 不附部分输出 map，消费者应保留 `NodeCompleted` payload。
- 取消收尾只有一个 100 ms 预算；区分 `cancelled:` 与 `cancellation_unconfirmed:`。外部副作用是否停止或撤销均不能从 future 取消推出；非让出执行器不享有严格墙钟收敛保证。
- 桌面只公布真实接线的只读工具，未实现工具返回稳定错误。Shell 在具备可验证的进程生命周期合同前拒绝执行；阻塞只读操作不占用异步 worker。

## 验证与审查

- DAG 旧实现 **8 failed / 1 passed**，修复后 **9/9**；最终 `poll_fn` 实现连续 **20 轮、180/180**。覆盖同批成功后拒绝、立即错误与永久 Pending、等待审批期间兄弟失败、首错不覆盖、panic 精确归属、无效 ID、串行审批及单一收尾预算。见[红测](evidence/2026-12-08-dag-terminal-red.txt)、[完整验证](evidence/2026-12-08-dag-terminal-green.txt)。
- 宿主旧实现 **3 failed / 1 passed**；实际 dispatcher 经 DAG 的新回归 **5/5**。Shell 无启动/无 marker 是修复后的新合同检查，未在旧实现上执行危险动作，不冒称红测。见[红测](evidence/2026-12-08-host-executor-red.txt)、[绿测](evidence/2026-12-08-host-executor-green.txt)。
- 节点 5 独立阶段 AI **38/38**（32 unit + 5 integration + 1 doctest）、宿主 **143/143**（139 unit + 4 integration）；严格 Clippy、fmt 与 AI 非测试 check/doc 通过。见[质量记录](evidence/2026-12-08-host-executor-quality.txt)。
- 主线程最终执行 `cargo test --offline -p aitools-ai -p tauri-plugin-aitools`、宿主独立 strict Clippy、`cargo fmt --all --check`，命令链 **exit 0**。此时工作区另含下一节点审批模块的 16 项测试，不能将它们计入节点 5 新增数。见[复核日志](evidence/2026-12-08-dag-host-reviewed.txt)。

诊断记录保留：初版多 worker 阻塞夹具错误假设唤醒任务一定在另一 worker 运行；修为由测试 driver 收齐两个阻塞入口确认再释放错误任务，未放宽终态、150 ms 或未知效果断言。独立宿主构建暴露 `select!` 只由 dev feature 提供；最终改为标准库 `poll_fn`，移除临时生产 macros 特性后上述复核仍通过。并行审批模块开发时曾出现其自身 2 项红测，未归因为 DAG 退化，也未删除历史失败。既有 Cargo manifest warning 保留。

主线程核对实际 diff 与 SPEC 判定；独立 standards 审查发现 1 项 should-fix：兄弟完成事件误清 `hitl_active`，使尚存审批失去失焦保护。已对实际 prompt 事件处理路径补真实红测（编译修正记录保留，随后断言失败），修为仅登记置位、审批解决/整轮 Drop 清理；同一断言转绿。最终宿主 **144/144**（140 unit + 4 integration）、strict Clippy、fmt 均通过。新增 [`spec_016_r6a_sibling_completion_preserves_pending_focus_guard`](../../crates/tauri-plugin-aitools/src/lib.rs)，证据：[红测](evidence/2026-12-08-dag-focus-red.txt)、[绿测与完整宿主门禁](evidence/2026-12-08-dag-focus-green.txt)。范围内已知审查项全部处置；全局跨运行 flag 生命周期将在节点 6 用真实 pending 登记替代，不声称本节点已解决跨 run 身份。

## 阻塞、交付边界与下一步

三项原生验收持续 **BLOCKED**。本轮只读复核的[签名证据](evidence/2026-12-08-native-signing-blocked.txt)为 **0 valid identities found**；TCC **未测量**，不能写成“权限拒绝”或“通过”。

- 签名 WebKit：需可用签名身份或可核验签名候选包、对应源码 commit/hash，以及受控桌面交互授权。
- 物理键盘 / IME：需同版本候选包、未锁屏且授权的环境、实际物理输入与系统 IME；先记录真实 TCC 状态，由用户决定授权。
- wake / RSS：需同一候选包、标准环境、冷/热 wake 与 idle owned-process-group RSS 原始样本。核心查询 benchmark 不可替代；既有性能门槛不变。

完整解阻条件见[任务 07](../design/agent-native-execution-issues/07-readonly-mvp-acceptance.md)。本轮未安装到 `/Applications`、修改用户资料或真实 MCP 配置、授予 TCC、发布应用。

本节点验收后推进[任务 03](../design/agent-native-execution-issues/03-approval-identity.md)：宿主生成 run/approval 身份、绑定调用方、登记生命周期清理、在途提交和旧流/回包隔离。完成节点独立提交并普通推送，不 force、不改 tag、不合 main。
