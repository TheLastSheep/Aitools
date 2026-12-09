# 2026-12-08 · 节点 7：提交态全套验证复跑与交付边界

**结论：节点 5、6 的改动在提交态 `50f6ef3` 上重新跑通全部规定的源码级门禁；不是原生应用发布或用户验收。** Rust **507 passed / 0 failed / 0 ignored**、renderer **77/77**、svelte-check **0 errors / 0 warnings**、build / SDK typecheck / 浏览器夹具 / **6** 回放 / **11** 审计全部 exit 0。三项签名相关验收继续 BLOCKED，本节点未生产任何签名制品，也未把核心 bench 读数当作 wake / RSS 门禁。

节点日期沿用 2026-12-08，实际执行到 2026-12-09 UTC；环境为本机 macOS / Apple Silicon（arm64）。复跑对象是已推送的两个提交：[节点 5 · DAG 首错终态](2026-12-08-05-dag-terminal.md)（`387b0f9`）与[节点 6 · 跨运行审批身份](2026-12-08-06-run-identity.md)（`50f6ef3`），合计 **58 文件 / +7,991 / −509**（相对节点 4 的 `97d9b08`）。复跑前 `git status --porcelain` 为空，因此下表的每个数字都对应提交态而非中间工作区。原始日志见[验证记录](evidence/2026-12-08-07-validation-rerun.txt)、[workspace 全量](evidence/2026-12-08-07-workspace-tests.txt)、[renderer 全量](evidence/2026-12-08-07-renderer-tests.txt)与[浏览器审计](evidence/2026-12-08-07-browser.txt)。

## 1. 门禁、命令与实际数据

命令默认在仓库根运行；renderer 的 Node tests 在 `packages/renderer-svelte` 运行。退出码用 `$?` 直接捕获，不经过管道（节点 6 曾因 `| tail` 把失败误报成 exit 0）。

| 验证 | 命令 | 实际结果 |
| --- | --- | --- |
| Rust 格式 | `cargo fmt --all --check` | exit **0**（提交态无需再格式化，与节点 6 收尾一致） |
| 严格 Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | exit **0**；仍有 **6** 条既有 Cargo **manifest** 告警（`enigo` / `xcap` 未使用、`workspace.package.version` 未使用字段、`aitools-core` 未使用 `aitools-telemetry`），warn-by-default 且不被 `-D warnings` 升级，未静默亦未在本节点修复 |
| 严格 rustdoc | `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace` | exit **0**；**3** 条同类 manifest 告警；产出 13 个 crate 文档 |
| Rust 全量 | `cargo test --workspace` | exit **0**；**56** 个结果摘要合计 **507 passed / 0 failed / 0 ignored**。节点相关 target：`aitools_ai` lib **52**、`tauri_plugin_aitools` lib **147**、`aitools_desktop_lib` **14** |
| 核心 parity | `cargo test -p aitools-core --test parity` | exit **0**；**5 passed / 0 failed** |
| Renderer 全量 | `node --test tests/*.test.ts` | exit **0**；**77 tests / 77 pass / 0 fail / 0 cancelled / 0 skipped**；新增 **21** 项均为 `spec_017_r3m_*`，节点 4 基线为 56 |
| Svelte 检查 / 构建 | `pnpm check` / `pnpm build` | exit **0** / **0**；`svelte-check found 0 errors and 0 warnings`；`dist/assets/index-BzJV96XC.js 176.99 kB │ gzip 58.15 kB`，✓ built in 792ms |
| SDK 类型 | `pnpm --filter @aitools/sdk typecheck` | exit **0**，无诊断（该包内脚本解析 renderer 的 `tsc`，避免 `npx` 未安装仍返回 0 的假通过） |
| 挂载浏览器审计 | `node packages/renderer-svelte/tests/launcher-agent-hitl-browser.mjs` | exit **0**；4 runs / 3 决定、DOM `120→119` 与 `120→1→Expired`、搜索往返、陈旧通道抑制、结算锁重试、未确认告警由宿主成功结算；隔离 Chrome profile 清理已验证。本次首跑即通过 |
| 金标回放 | `for f in tests/traces/*.ztrace; do … harness replay "$f" --assert-no-anomalies; done` | **6/6 OK**，每份 `anomalies=0 errors=0` |
| 插件审计 | `for d in plugins/builtin/* examples/plugins/*; do … plugin audit "$d"; done` | **11/11 OK**（8 builtin + 3 examples），每份 `skill_valid: true`、`warnings: []` |
| 核心 bench | `cargo bench --offline -p aitools-core --bench wake_latency` | exit **0**；1,200 特征检索 **P50=943 µs / P99=1,414 µs**（预算 ≤ 5,000 µs）、LMDB `get_doc` **0/1 µs**（SPEC-000 P50 ≤ 300 / P99 ≤ 5,000 µs）。整数微秒分辨率，`0 µs` 是下限而非零成本 |

节点 6 新增 Rust 回归在本复跑全部 `ok`：`spec_007_r7a_*` **16**、`spec_016_r6b_*` **7**、`spec_011_r5c_*` **4**（共 27 项）。`cargo test -p aitools-telemetry` 未单独再跑——工作区全量已包含该 crate（`aitools_telemetry` lib 18 项通过）。

## 2. 复跑中修正的记录问题

- **命令写法不精确**：节点 6 的[原生读数证据](evidence/2026-12-08-r6b-native-readings.txt)把回放与审计记成多路径一次性调用；`--help` 显示 `harness replay` 只接受单个 `<FILE>`、`plugin audit` 只接受单个 `<DIR>`，逐文件循环才是真实执行方式。结果（6/6、11/11）未变，已在原文件加指向本节点字面循环命令的说明，未改写其历史结论。
- **既有 workspace 失败已消除**：路线里两项失败 `spec_016_r7_tray_quit_signals_only_the_verified_owner` 与 `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node` 在本次 507 项运行中均为 `... ok`（分别由节点 1a、1b 定位为夹具问题并修复）。据此把 [ticket 07](../design/agent-native-execution-issues/07-readonly-mvp-acceptance.md) 的“已知 workspace 两项失败得到解释、修复或显式发布阻断”一项勾掉，其余条目保持未勾选。

## 3. 阻塞清单与解阻条件

`/usr/bin/security find-identity -v -p codesigning` 仍为 **0 valid identities found**；TCC **未测量**——既不是“权限拒绝”，也不是“通过”。以下三项保持 BLOCKED，源码测试、模拟 IPC、Chromium 夹具与核心 bench 均不能解锁：

- **签名 WebKit**：需要可用签名身份，或用户提供的、可核验签名属性的候选包；该包必须对应本轮 commit，记录 hash 与签名/公证属性，并授权在受控桌面验证审批、拒绝、超时、重试与迟到回包。旧包或 ad-hoc 构建不能冒充签名验收。
- **物理键盘 / IME**：需要对应版本候选包、未锁屏且用户授权的交互环境、真实物理首键与系统 IME 操作；先如实记录所需 TCC 状态，由用户决定是否授权，不自动授予、不代写权限结论。
- **wake / RSS**：需要同一候选包、明确硬件/系统/显示器/电源条件、实际权限状态、规范的冷/热 wake 与 idle owned-process-group RSS 原始样本。沿用 P50 ≤ 8 ms、P99 ≤ 15 ms、selection copy ≤ 55 ms、idle RSS ≤ 45 MB；核心查询 bench 不可替代，未达标不降低现有预算。

本轮授权范围仍是源码实现、测试、文档与 `codex/compat-gaps` 的普通提交/推送。未做且未授权：签名或公证构建、安装/覆盖 `/Applications`、修改真实用户资料或 MCP 客户端配置、授予 TCC、发布或版本晋升、Windows/Linux、真实子进程终止与文件 undo。

## 4. 交付边界

- **source-verified ≠ 原生验收**：[ticket 03](../design/agent-native-execution-issues/03-approval-identity.md) 与 01、02 的勾选只表示源码与自动化层闭环。原生系统验收单列于 ticket 07。
- **进程级取消未实现**：节点 5/6 关闭的是 DAG 终态收敛、事件与身份隔离、单 active run 拒绝；宿主仍是协作式收尾，`source-level` ≠ `process-level cancellation`。
- **审批身份不是凭据**：run / approval ID 是内存关联值，用于防串线，不构成鉴权；调用方身份取 `webview.label()`，真正的信任边界仍在宿主。
- **单 active run 是可用性取舍**：第二次提交以 `agent_run_busy` 被拒而不是排队，避免重叠执行；排队式多 run 未实现。
- **`has_pending()` 是同步快照**：它顺带清理过期与已关闭通道，但不是预留；调用后仍可能出现新的在途审批。
- **feature 分支 push ≠ 远端 CI 绿**：`.github/workflows/sdd-gate.yml` 只在 main push 或 PR 触发，`codex/compat-gaps` 的流水线状态未观测。

## 5. 下一步

按依赖顺序，源码内可推进的是 [ticket 05：有界 stdio 入口与明确协议版本](../design/agent-native-execution-issues/05-protocol-boundary.md)（`ready-for-agent`，不依赖签名环境）；ticket 04、06 需要先有可关联的执行收据与真实工具目录。三项原生验收只在具备对应候选包与授权后才有意义，不宜继续用源码测试逼近。

返回[进度索引](README.md)。
