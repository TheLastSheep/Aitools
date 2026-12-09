# 节点进度索引

每个完成节点记录：做了什么、验证命令与前后数据、遗留/阻塞、下一步。原始证据位于 `evidence/`，测试结果按来源和日期区分。

| 日期 / 节点 | 内容 | 验证边界 |
| --- | --- | --- |
| [2026-12-08 · 阶段补录](2026-12-08-00-stage-summary.md) | 前几轮兼容、安全、Agent UI 与真实 MCP 闭环 | 汇总已留存证据，不虚构重跑 |
| [2026-12-08 · 节点 1a](2026-12-08-01a-tray-fixture.md) | 托盘 owner 自重入夹具、严格路径身份回归 | 桌面源码测试 14/14，非签名包验收 |
| [2026-12-08 · 节点 1b](2026-12-08-01b-node-compat-fixtures.md) | QuickJS 镜像补通知与生命周期注册 | parity 13/13，非六插件真实语料验收 |
| [2026-12-08 · 节点 2](2026-12-08-02-import-boundaries.md) | UPX/UPXS 拒绝依据与同源目录 / ATP 对照 | 格式 3 红→绿，元数据 2/2，CLI 130/130；非上游包验收 |
| [2026-12-08 · 节点 3](2026-12-08-03-hitl-reply-isolation.md) | 迟到审批回包仅影响仍有效的原卡 | HITL 9/9、renderer 56/56；浏览器重跑通过，非跨 run / 原生验收 |
| [2026-12-08 · 节点 4](2026-12-08-04-final-validation.md) | 最终全套验证、提交清单及交付边界 | Rust 465/465、renderer 56/56、6 回放 / 11 审计；签名原生待验 |
| [2026-12-08 · 节点 5](2026-12-08-05-dag-terminal.md) | DAG 首错锁存、有界收尾、真实只读宿主 | DAG 9/9 + 20 轮、宿主 144/144（含 6 新回归）；非进程取消 / 原生验收 |
| [2026-12-08 · 节点 6](2026-12-08-06-run-identity.md) | 跨运行审批身份、单 active run、前端未确认态 | Rust 507/507、renderer 77/77、夹具 4 runs / 3 决定；非原生验收 |
| [2026-12-08 · 节点 7](2026-12-08-07-final-validation.md) | 提交态 `50f6ef3` 全套门禁复跑、记录纠偏与交付边界 | Rust 507/0/0、renderer 77/77、6 回放 / 11 审计、bench 943/1414 µs；三项原生验收 BLOCKED |
| [2026-12-09 · 节点 8](2026-12-09-08-r3j-deadline.md) | R3j 审批到期边界：去掉未经认可的 300 秒本地缩短 | 2 项真红→12/12、renderer 80/80、Rust 未改为 507/0/0；三项原生验收 BLOCKED |
| [2026-12-09 · 节点 9](2026-12-09-09-r3b-stdio-framing.md) | SPEC-009-R3b 有界 stdio 帧与显式版本合同（任务 05） | 13 项真红→15/15 + 3 模块守卫、CLI 130→148、工作区 525/0/0、10 处变异全致死；进程级总额与原生验收仍未闭环 |
| [2026-12-09 · 节点 10](2026-12-09-10-r3c-acceptance.md) | SPEC-009-R3c 外部 Agent 验收清单落地（任务 05 收口） | 清单 **29 automated / 4 source-only / 9 blocked** + 5 个锁步用例、CLI 148→153、工作区 530/0/0、10 处变异全致死（V1 让 5 用例集体超时）；`mcp.rs` 未改；第三方客户端联调 BLOCKED |
| [2026-12-09 · 节点 11](2026-12-09-11-r3d-transport-refusal.md) | SPEC-009-R3d `mcp serve --transport` 在解析期拒绝非 stdio（任务 05 传输提示复核） | 4 项真红→6/6、CLI 153→159、工作区 536/0/0、6 处变异全致死；非法值 exit 2 且 `stdout` 零字节、帮助给出 `[possible values: stdio]`；**未实现 HTTP**，`mcp.rs` 未改；三项原生验收 BLOCKED |
| [2026-12-09 · 节点 12](2026-12-09-12-r3e-pagination.md) | SPEC-009-R3e `tools/list` 分页、按 `tool_id` 排序、游标随目录指纹过期（任务 06 的 06a） | 红 4/5 → **10/10** 用例、CLI 159→169、工作区 536→546、帧 959→1071 字节、10 处变异全致死；`nextCursor`/`resultType`/`ttlMs`/`cacheScope`/`io.aitools/catalogFingerprint` 上线，三类 `-32602` 游标拒绝各带 `data.reason`；**多页遍历 `source-only`**（`is_executable` 白名单使第二页不可从外部驱动）、`list_changed` 未实现且不可实现；06b/04b 与三项原生验收 BLOCKED |

返回[文档索引](../README.md)。
