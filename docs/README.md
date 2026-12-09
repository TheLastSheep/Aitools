# 文档索引

- [节点进度与验证证据](progress/README.md)：每节点的范围、前后数据、阻塞与下一步。
- [前几轮阶段性总结（2026-12-08 补录）](progress/2026-12-08-00-stage-summary.md)：分清历史验证与本轮验证，不以聊天作为唯一记录。
- [Agent 原生执行底座 Review 与路线](design/agent-native-execution-roadmap.md)：已知阻塞、分阶段目标与任务依赖。
- [SDD 工作流](../CONTRIBUTING.md)：规格先行、测试追溯和验证门禁。
- [规格目录](specs/)：[架构约束](specs/SPEC-000-architecture-invariants.md)、[CLI/MCP](specs/SPEC-009-cli-mcp-skills-and-dsh.md)、[Agent 编排](specs/SPEC-011-agent-orchestration-and-memory.md)、[离线导入](specs/SPEC-012-three-tier-ecosystem-sdk-and-migration.md)、[插件运行时](specs/SPEC-015-ztools-zero-mod-runtime.md)、[桌面宿主](specs/SPEC-016-desktop-wiring-and-security.md)、[UI](specs/SPEC-017-production-ui-and-builtin-plugins.md)。
- [ZTools 平替验收](verification/ztools-replacement.md)、[使用链路](verification/ztools-usage-check.md)、[兼容矩阵](verification/ztools-compat-matrix.md)：原生、fixture、mock 和用户验收分层记录。
- [外部 Agent MCP 接入验收清单](verification/mcp-external-agent-acceptance.md)：stdio 的逐帧合同、`server/discover` 探测顺序、每项的 `automated` / `source-only` / `blocked` 状态与复跑命令。

## 2026-12-08 节点

- [1a：托盘退出夹具](progress/2026-12-08-01a-tray-fixture.md)
- [1b：QuickJS 镜像夹具](progress/2026-12-08-01b-node-compat-fixtures.md)
- [2：离线导入边界](progress/2026-12-08-02-import-boundaries.md)
- [3：审批回包前端隔离](progress/2026-12-08-03-hitl-reply-isolation.md)
- [4：最终综合验证与交付边界](progress/2026-12-08-04-final-validation.md)
- [5：DAG 首错收敛与真实桌面执行](progress/2026-12-08-05-dag-terminal.md)
- [6：跨运行审批身份与宿主执行器所有权](progress/2026-12-08-06-run-identity.md)
- [7：提交态全套验证复跑与交付边界](progress/2026-12-08-07-final-validation.md)

## 2026-12-09 节点

- [8：SPEC-017-R3j 审批到期边界收口](progress/2026-12-09-08-r3j-deadline.md)
- [9：SPEC-009-R3b 有界 stdio 帧与显式协议版本合同](progress/2026-12-09-09-r3b-stdio-framing.md)
- [10：SPEC-009-R3c 外部 Agent 验收清单落地](progress/2026-12-09-10-r3c-acceptance.md)
- [11：SPEC-009-R3d `--transport` 在解析期拒绝非 stdio](progress/2026-12-09-11-r3d-transport-refusal.md)
- [12：SPEC-009-R3e `tools/list` 分页、确定排序与游标过期（任务 06 的 06a）](progress/2026-12-09-12-r3e-pagination.md)
- [13：SPEC-009-R8 验收清单 §7 的可执行门禁与门禁自身验证（任务 05 验收面）](progress/2026-12-09-13-gate-script.md)

“已实现”“自动化已验证”“原生已验证”“用户接受”不互相替代。历史失败记录保留，后续修复用新节点链接说明，不改写旧数据。
