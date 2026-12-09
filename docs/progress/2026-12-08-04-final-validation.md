# 2026-12-08 · 节点 4：综合验证与交付边界

**结论：本轮源码节点与规定的自动化门禁已完成；不是原生应用发布或用户验收。** 两项稳定失败均定位为测试夹具问题，原严格行为断言未放宽。另完成导入边界证据及前端迟到审批回包修复，历史工作和各节点均已落盘、关联索引及 SPEC。

节点日期沿用 2026-12-08，实际执行跨至 2026-12-09 UTC；环境为本机 macOS / Apple Silicon。最终 Rust 全套在官方来源 URL 及精确断言修正后重新运行，renderer / 浏览器验证针对节点 3 的最终源码；此后只改文档和日志空白。

## 1. 节点完成情况与前后对比

| 节点 | 做了什么、前后数据 | 完成层级 / 遗留 |
| --- | --- | --- |
| [00：阶段补录](2026-12-08-00-stage-summary.md) | 归档前几轮兼容、遥测、Agent UI 与 MCP；补齐路线及七个后续任务 | 历史证据汇总，不冒称重新运行 |
| [1a：托盘退出夹具](2026-12-08-01a-tray-fixture.md) | 复制并重签系统 `sleep` 的夹具实际 SIGILL；改为健康的测试二进制自重入及 ready 握手。定向 **0/1 → 1/1**，desktop **14/14** | 未改生产 owner 判定；仍严格校验完整 canonical path、拒绝同名异目录、确认 SIGTERM；非真实托盘验收 |
| [1b：QuickJS 镜像夹具](2026-12-08-01b-node-compat-fixtures.md) | 无本地上游备份时，local-ip 镜像根本没调用通知，markdown 镜像漏生命周期注册；只补调用。定向 **0/1 → 1/1**，整份 parity **13/13** | 保留通知、生命周期、PureRustOnly、不可用 Node 路径和源 hash 断言；不等于六个真实上游插件验收 |
| [2：导入边界](2026-12-08-02-import-boundaries.md) | UPXS 分类与证据、UPX 理由和未知格式提示：**3 项真红 → 3 项绿**。同源目录 / ATP 两条已有行为回归：修改前后均 **2/2**；定向 **35/35**、CLI **130/130** | 目录输出 0755/0644、保留空目录；ATP 丢执行位/空目录、加清单。内部链接目录拒绝，ATP 物化；源 hash/mode/link 不变，preload 未执行。没有改 packer 或实现解密 / 真实 Ed25519 |
| [3：审批卡回包隔离](2026-12-08-03-hitl-reply-isolation.md) | 新增三项受控异步回归从失败到通过；HITL store **5 → 9**，renderer **52 → 56**。同卡 identity guard 覆盖 try/catch/finally，复核期限 | 24 组终态/回包组合、3 组旧 finally 变体；时钟 **120→119→1→0**，到期额外 IPC **0**。仅前端卡身份，不是宿主 / 跨 run 隔离 |
| 4：本综合节点 | 全工作区从此前 R3k 的 **453 通过 / 2 失败**到本次 **465 通过 / 0 失败 / 0 忽略** | 453 + 两项修复 + 五项 MCP + 五项导入回归 = 465；增加测试不代表新增原生验收或性能改善 |

本轮主线程复核实际 diff、红绿证据和规格映射，没有用代理摘要代替代码审查。两项夹具提交另经独立只读 standards pass，未发现 blocking / should-fix；该结论不扩大为全仓安全审计。UI 和导入窄切片的规格、失败模式及实现复核已完成，路线中既有运行时阻塞继续保留。

## 2. 最终门禁、命令与数据

命令默认在仓库根运行；renderer 的 Node tests 在 `packages/renderer-svelte` 运行。原始日志保留失败与诊断，只规范行尾及 EOF 空白。

| 验证 | 命令 / 范围 | 实际结果与证据 |
| --- | --- | --- |
| Rust 格式 | `cargo fmt --all --check` | exit 0；最终质量命令链的第一项 |
| 全工作区 Clippy | `cargo clippy --offline --workspace --all-targets -- -D warnings` | exit 0；[质量日志](evidence/2026-12-08-rust-quality.txt) |
| 全工作区 rustdoc | `RUSTDOCFLAGS='-D warnings' cargo doc --offline --workspace --no-deps` | exit 0；同一质量日志 |
| Rust 全量 | `cargo test --offline --workspace --no-fail-fast` | exit 0；56 个结果摘要合计 **465 passed / 0 failed / 0 ignored**；两项原失败均再次通过。[完整日志](evidence/2026-12-08-workspace-tests.txt) |
| Renderer 全量 | `node --test tests/*.test.ts` | exit 0；**56/56**，0 failed / cancelled / skipped。[日志](evidence/2026-12-08-hitl-reply-renderer-tests.txt) |
| Svelte check / build | `pnpm --filter @aitools/renderer-svelte check` / `build`（实际在包目录执行等价 `pnpm check && pnpm build`） | exit 0；**0 errors / 0 warnings**，143 modules 生产 build 成功。[日志](evidence/2026-12-08-hitl-reply-check-build.txt) |
| SDK typecheck | `./packages/renderer-svelte/node_modules/.bin/tsc -p packages/aitools-sdk/tsconfig.json --noEmit` | exit 0，无输出 |
| 既有 mounted App 审批流程 | `node packages/renderer-svelte/tests/launcher-agent-hitl-browser.mjs` | 首次 Chrome 启动等待失败；诊断后**原样重跑通过**，未修改等待预算或业务断言。[失败](evidence/2026-12-08-hitl-browser-initial-failure.txt)、[启动诊断](evidence/2026-12-08-hitl-browser-launch-diagnostic.txt)、[通过](evidence/2026-12-08-hitl-browser.txt) |
| 核心基准 | `cargo bench --offline -p aitools-core --bench wake_latency` | exit 0；搜索 P50/P99 **1,009/2,293 µs**；LMDB **0/1 µs**。[日志](evidence/2026-12-08-core-benchmark.txt) |
| Golden traces | 对 `tests/traces/*.ztrace` 逐个执行 `cargo run --offline -p aitools-cli -- harness replay "$f" --assert-no-anomalies` | **6/6**，全部零错误 / 零异常。[日志](evidence/2026-12-08-replay-and-audits.txt) |
| 插件静态 audit | 对 `plugins/builtin/* examples/plugins/*` 逐个执行 `cargo run --offline -p aitools-cli -- plugin audit "$p"` | **11/11**（8 内置 + 3 示例），各项 warnings 为空；同上日志 |

### 诊断与证据限制

- 严格 Clippy / rustdoc 通过不等于整段输出零 warning。Cargo 仍报告 workspace 的 `enigo`、`xcap`、`workspace.package.version`，以及 `aitools-core` 的未使用 `aitools-telemetry` 依赖；未擅自清理依赖或修改配置。
- Renderer 全测试输出有 Vite `The build was canceled` 和 WebSocket 端口占用诊断，但测试计数与退出码通过。Chromium 首次失败发生在浏览器启动前置阶段；独立临时 profile 检查时 Chrome 存活且 DevTools 文件存在，随后原样重跑通过。启动稳定性根因未定，不能仅凭重跑宣布已修复。所有诊断均保留。
- Chromium 是真实 Svelte App + mock Tauri IPC，只覆盖初始倒计时、拒绝禁用、失败/跳过、保留响应及 Run Again；R3l 的新回包矩阵、倒计时跳秒/过期、搜索往返和第二卡证据仍在 store 层，不声称浏览器或原生覆盖。
- 核心 bench 为 1,200 个特性、200 次搜索及 200 次存储查询。搜索本次均低于 5,000 µs，LMDB 低于 P50 300 / P99 5,000 µs；预算由读数比较，runner 本身不硬断言。**0 µs 是整微秒分辨率，不是零成本。** 历史 2026-11-19 搜索为 605/1,308 µs，本次不是同条件 A/B，不能归因或宣称性能提升。
- 核心查询不等于全局热键到可见首帧，也不测 selection copy、RSS、安装包体积；本轮没有放宽 P50 8 ms / P99 15 ms、选择复制 55 ms、idle RSS 45 MB 或安装包 18 MB 的产品门槛。
- Golden replay、静态 audit、合成包、镜像插件和纯函数 MCP 都不等于真实桌面插件业务验收。当前 CI 配置只在 main push / PR 触发；本次 feature branch push 不代表远端 CI 已运行。

最终归档检查：23 份相关 Markdown 中 **412 个本地文件 / 目录链接目标全部存在**（不将锚点存在性混作已校验）；本轮日期前缀下全部 TXT 行尾干净且仅一个 EOF 换行，`git diff --check` 通过。两次提交准备阶段发现的日志空白均只清理空白后重新校验，未跳过检查或改写失败内容。

## 3. 提交与推送

以下七个原子提交已正常推送至 `origin/codex/compat-gaps`：

| 提交 | 范围 |
| --- | --- |
| `d845edd` | 归档既有 R3j/R3k 审批生命周期与失败时间线，配对 SPEC-011/017 |
| `8022d68` | 三个真实离线 MCP executor，拒绝客户端自授权与占位成功，配对 SPEC-009/013 |
| `5c18278` | 托盘健康自重入夹具，配对 SPEC-016 与节点 1a |
| `ebdcd2d` | QuickJS 镜像通知及生命周期，配对 SPEC-015 与节点 1b |
| `758f671` | 历史阶段补录、文档索引和 Agent 路线 |
| `0a9d4f0` | 导入分类 / 拒绝依据、同源回归，配对 SPEC-009/012 与节点 2 |
| `7fdc85d` | 前端审批卡回包隔离，配对 SPEC-017、节点 3 与局部路线状态 |

本报告、最终全量日志、SPEC-000 状态及 README 的 MCP 真实性说明单独作最终文档提交。最终远端同步及工作树状态在交付前用 Git 核对；文档不嵌入自身提交 SHA。全程没有 force、amend、跳过 hook、修改 Git config、改 tag 或合并 main。

## 4. 未完成、外部阻塞与下一步

### 可继续开发，但仍为代码阻塞

优先推进[任务 02：执行终态可信与首错收敛](../design/agent-native-execution-issues/02-execution-terminal.md)：受控回归先复现“同批成功被 HITL 失败丢弃”和“立即 Err + 永久 Pending 不收敛”，再实现保留已完成结果及有界收尾，并关闭桌面宿主未接线工具的 `executed` 占位。该节点不是被签名证书卡住。

随后完成[任务 03：run/node/approval 身份](../design/agent-native-execution-issues/03-approval-identity.md)：约束重叠 `submitAgentTurn`、旧事件/回包、同名节点、过期/取消 broker 登记与身份绑定清理。R3l 只修复原确认卡回包，不能关闭整票。任意进程终止、撤销副作用、调用收据、有界 MCP framing / 协议升级、真实外部 MCP 连接生命周期仍是后续工作；此前不扩大高风险工具面。

导入链路保持证据边界：UPX 当前缺项目内已验证格式合同 / 合法可复现实例；UPXS 官方说明了加密和开发者签名，不等于完整 schema 或解密授权。若将来扩格式，先补合同与合法样本；ATP 真实 Ed25519 签名 / 验证尚未实现。六个真实上游插件、Windows/Linux 均未由本轮验收。

### 签名与原生待验

只读 `/usr/bin/security find-identity -v -p codesigning` 返回 **0 valid identities found**，当前机器没有可用 Developer ID 证书身份，因此当前分发签名 / 公证路径受阻。**这不阻止所有本地 ad-hoc 构建或隔离原生测试**，也不能笼统归因于权限。

当前代码对应的新候选包、签名 WebKit Agent 审批 / 托盘、物理首键与系统 IME、Finder / OCR、实际 wake / RSS 等原生场景尚未完成。须准备明确版本与签名属性的候选包，在用户授权的受控桌面环境验证；历史安装包不能代替本次源码。当前 TCC 状态未重新测量，未发现可归为本轮事实的权限拒绝，历史锁屏或采集失败不挪用为当前结论。

本轮没有安装或覆盖 `/Applications`、修改真实用户资料 / MCP 客户端配置、授予 TCC 权限或发布应用。所有节点的“已实现 / 自动化已验证”与“原生已验证 / 用户接受”严格分开。

## 5. 入口与官方来源

- [节点索引](README.md)、[文档索引](../README.md)、[SPEC-000 当前状态](../specs/SPEC-000-architecture-invariants.md)、[Agent 路线](../design/agent-native-execution-roadmap.md)。
- [uTools v5.0.0 官方发布说明](https://res.u-tools.cn/update_description/5.0.0/index.html)、[官方更新日志](https://www.u-tools.cn/changelog/)：UPXS 加密 / 开发者签名说明及发布日期；[已留存原文与核查记录](evidence/2026-12-08-upxs-official-source.txt)。供应商说明不是包格式解析实现或密码学认证证据。
