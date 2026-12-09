# 07：外部客户端与 macOS 原生验收

**What to build:** 首个只读 Agent 执行 MVP 在真实外部客户端可用，桌面确认与重试在原生运行环境中与协议结果一致，形成可发布与不可发布的明确结论。

**Blocked by:** 02：执行终态可信与首错收敛；03：轮次与审批身份隔离；04：可关联的本地执行收据；05：有界 stdio 入口与明确协议版本；06：渐进工具发现与描述固定。

**Status:** BLOCKED；优先级 P1，外部安装、真实配置修改和发布须按当时授权执行。

**2026-12-08 原生验收阻塞边界（本轮重核）：** `/usr/bin/security find-identity -v -p codesigning` 返回 `0 valid identities found`；TCC **未测量**，不是“权限拒绝”，也不是“通过”。以下三项持续 BLOCKED，源码、模拟 IPC 和 Chromium 测试不能解锁：

- **签名 WebKit：** 需要可用签名身份或用户提供可核验签名属性的候选包；候选包必须对应本轮 commit，记录 hash、签名/公证属性，并授权在受控桌面验证审批、拒绝、超时、重试和迟到回包。不能用旧包或 ad-hoc 构建冒充签名验收。
- **物理键盘 / IME：** 需要对应版本的候选包、未锁屏且用户授权的交互环境、真实物理首键和系统 IME 操作；先实际记录所需 TCC 状态，由用户决定是否授权，不自动授予或代写权限结论。
- **wake / RSS：** 需要同一候选包、明确硬件/系统/显示器/电源条件、实际权限状态、规范的冷/热 wake 和 idle owned-process-group RSS 样本及原始记录。沿用 P50 ≤ 8 ms、P99 ≤ 15 ms、selection copy ≤ 55 ms、idle RSS ≤ 45 MB 的门槛；核心查询 bench 不可替代。

本轮仅授权源码实现、测试、文档和 `codex/compat-gaps` 普通提交/推送；没有安装覆盖 `/Applications`、修改真实用户资料或 MCP 客户端配置、授予 TCC 或发布应用的授权。

**2026-12-08 节点 7 复核：** 下面“已知 workspace 两项失败”一项在本节点关闭——`spec_016_r7_tray_quit_signals_only_the_verified_owner` 与 `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node` 由节点 1a / 1b 定位为测试夹具问题并修复，在提交态 `50f6ef3` 的[全套复跑](../../progress/2026-12-08-07-final-validation.md)中随 **507 passed / 0 failed / 0 ignored**（56 个结果摘要）一并 `ok`，不是只挑部分 crate 的绿灯。本 ticket 其余条目仍未满足：外部客户端、macOS 原生审批链路、同包 wake/RSS/包体、能力边界说明都依赖下面的候选包与授权前提；节点 6 关闭的 03 只是 source-verified。剩余源码任务见 [05：协议边界](05-protocol-boundary.md)（ready-for-agent）与 [04](04-execution-receipt.md) / [06](06-progressive-discovery.md)（blocked）。

- [ ] 选两种实际可用外部客户端，记录版本、隔离配置、协议协商、目录和三工具真实输出；不可用时明确阻塞，不用自制 client 冒充生态验证。
- [ ] 客户端错误、业务错误、进程重启后仍能继续使用；失败不能留下伪成功收据。
- [ ] macOS 原生环境验证拒绝/超时、搜索往返、第二轮确认及迟到回包，证据与 mock 浏览器测试分开。
- [x] 已知 workspace 两项失败得到解释、修复或显式发布阻断；不得只引用部分 crate 全绿。
- [ ] 使用同一候选包测 wake P50/P99、idle RSS 和包体，报告环境、样本量和原始值；未达标不降低现有预算。
- [ ] Windows/Linux、真实进程终止和文件 undo 不在本次只读验收中；产品说明明确能力边界。
- [ ] 没有用户授权时不安装到系统、不修改真实客户端配置、不推送或发布。
