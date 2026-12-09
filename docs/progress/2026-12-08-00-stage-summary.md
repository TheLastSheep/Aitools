# 2026-12-08 · 前几轮阶段性总结（补录）

## 范围与状态

补录截至本轮开始的 `codex/compat-gaps` 开发进展，区分已经提交的兼容/遥测工作与此前尚未提交的 Agent UI、MCP 切片。状态：源实现有进展，发布仍有阻塞；不是正式替代版验收。本轮用户授权后，按独立关注点提交并正常推送，不改 tag、不合入 main。

## 做了什么

1. 已有提交 `64f1ff2` 记录 `.atp` 执行位/空目录/链接差异；`4328bd4` 收口 ZTools 兼容和能力错误；`2847a45` 加入默认关闭的错误遥测及 Agent 导出。未实现 API 保持明确失败，不伪装正常返回。
2. SPEC-017-R3j/R3k：宿主传递审批期限，renderer 保存确认卡、倒计时、决策状态和失败时间线；支持拒绝/超时的步骤终态与重新提交入口。
3. 审查发现 DAG 同批成功丢失、首错后挂起，以及 UI 重叠轮次/迟到回包覆盖状态。撤回“red-by-construction”等过宽验证说法；这些并发阻塞没有被原有绿测覆盖。
4. SPEC-009-R3a：去掉 MCP 客户端自报批准和 `Executed` 假成功；复用 toolkit 实际执行 JSON 格式化、Base64 编码/解码，目录只公布真实能力，增加字段及大小限制。没有接高风险 OS 动作。
5. 结合调研形成[执行底座路线](../design/agent-native-execution-roadmap.md)及七个依赖任务，保留现有 GUI 与存储，不全盘重写。

## 历史验证前后对比

| 切片 | 前 → 后 | 解释 |
| --- | --- | --- |
| 兼容/遥测工作 | workspace 436/439 → 449 通过，均有相同 2 个失败 | 见 SPEC-015/016/028 的日期记录；不是本轮新跑结果 |
| R3j/R3k | Rust 449 → 450 → 453 通过，2 失败不变；renderer 47 → 50 → 52 全通过 | 已有 fmt/strict Clippy/rustdoc、Svelte 0 errors/0 warnings、build 及模拟 IPC Chromium 记录 |
| 真实 MCP 闭环 | 新增测试旧实现 0/5 → 修复后 5/5；CLI + toolkit 143/143 | 真 CLI 子进程 initialize/list/call；不是外部 Agent 客户端或原生宿主验收 |
| 本轮开始复现 | 托盘 0/1，QuickJS 0/1 | 见 [托盘原始失败](evidence/2026-12-08-tray-baseline.txt)、[local-ip 原始失败](evidence/2026-12-08-local-ip-baseline.txt)。托盘首次错误 exact 筛选为 0 tests，不算证据；修正筛选后复现 |

## 遗留与阻塞

- 稳定失败：托盘进程身份返回 NotOwner，QuickJS local-ip 通知断言失败。本轮优先诊断实现与夹具，不放宽断言。
- Agent 并发与审批代际仍有发布阻塞；已有 Chromium 测试只覆盖初始倒计时，不代表跳秒、过期或第二张确认卡安全。
- `.upx/.upxs` 当前拒绝，需补完整且可追溯的依据；目录与 `.atp` 元数据差异要加强同源对照。
- 没有新签名包、原生 Agent 流程、物理键盘/IME、Windows/Linux、系统进程取消或任意文件 undo 证据。已存 wake/RSS 未达预算，不通过文档改口消除。

## 下一步

按用户顺序：稳定失败修复 → 格式拒绝与导入差异 → 可量化 UI 项 → 全套门禁。每节点写新报告、在本索引与对应 SPEC 挂链接，代码与规格配对作原子提交。

## 对应规格

[SPEC-009](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)、[SPEC-011](../specs/SPEC-011-agent-orchestration-and-memory.md)、[SPEC-013](../specs/SPEC-013-bidirectional-mcp-skills-and-dsh.md)、[SPEC-015](../specs/SPEC-015-ztools-zero-mod-runtime.md)、[SPEC-016](../specs/SPEC-016-desktop-wiring-and-security.md)、[SPEC-017](../specs/SPEC-017-production-ui-and-builtin-plugins.md)、[SPEC-028](../specs/SPEC-028-error-telemetry.md)。
