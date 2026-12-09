# 节点 9 · SPEC-009-R3b：有界 stdio 帧与显式协议版本合同（2026-12-09）

- **仓库 / 分支：** `/Users/harris/Desktop/aitools` · `codex/compat-gaps` · 基线提交 `e23647d`（节点 8）
- **对应任务：** [05 有界协议入口及版本兼容](../design/agent-native-execution-issues/05-protocol-boundary.md)
- **规格：** [SPEC-009-R3b](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)（版本 1.1.0 → 1.2.0）
- **本轮范围：** 只动 stdio 适配层与文档；没有实现 HTTP/Streamable HTTP，没有接入外部 MCP 客户端，没有触碰桌面审批通道，没有新增第四个工具。

## 1. 结论

stdio 适配层现在同时说两种协议版本，并且坏消息不会杀死会话：**15 项 R3b 协议测试全绿**（其中 13 项在旧实现上真实失败），加上 3 项模块内守卫，CLI crate 由 **130 → 148** 个测试（lib 目标 32），末态整树复跑的工作区是 **525 passed / 0 failed / 0 ignored**（57 个结果摘要，见[全套门禁日志](evidence/2026-12-09-09-r3b-validation.txt)）。三处此前的假象被消除：超长行不再整行吃进内存、畸形 JSON 不再让进程当机、`2026-07-28` 客户端不再被当成旧版处理。R3a 的三个纯文本工具结果合同未回退；渲染端 80/80、回放 6/6、审计 11/11 在同一棵树上保持不变。

## 2. 规格先行与取证

写合同前用官方规范页核对事实（不是凭记忆）：2026-07-28 的 stdio 传输、每请求 `_meta` 必填字段、错误码表、`server/discover` / `DiscoverResult` / `UnsupportedProtocolVersionError`，以及 2025-11-25 的 `initialize` 协商与 `ping`。要点落成三条硬约束：

1. 帧是单条换行分隔 JSON-RPC 消息，解析前必须有字节上限，且输入文本（64 KiB）、结果文本（256 KiB）、序列化帧（1 MiB）、单帧读取分配（同为 1 MiB）是**四个互不等价**的预算——旧文本里那句“把 64 KiB 说成传输防护”正是本票要拆掉的误解。
2. 可恢复错误必须回一帧协议错误后继续处理下一条；不可恢复的 I/O 失败必须显式非零退出。`stdout` 只允许出现完整协议帧，诊断走 `stderr`。
3. 版本判定只看 `params._meta` 是否携带 `io.modelcontextprotocol/protocolVersion` 或 `io.modelcontextprotocol/clientCapabilities`：只带 `progressToken` 这类无关 `_meta` 的请求必须继续走旧路径，不能凭空触发版本错误。

## 3. 真红：先让测试在旧实现上失败

只加入两个常量与一条未限长的 `read_bounded_frame` 接缝，`crates/aitools-cli/src/mcp.rs` 的处理逻辑仍是节点 8 的版本，然后运行新协议测试：

```
$ cargo test --offline -p aitools-cli --test mcp_protocol
test result: FAILED. 2 passed; 13 failed; 0 ignored
```

原始日志（超长帧 payload 按 300 字节规则截断并注明真实长度）：
[2026-12-09-09-r3b-framing-red.txt](evidence/2026-12-09-09-r3b-framing-red.txt)。失败原因逐条对应缺陷，而不是断言写错：

- 1 MiB+ 的行被判定成普通 `Frame`（旧接缝用 `read_until` 无限缓冲）；
- 第一条畸形 JSON 直接让 `serve_mcp_frames` 返回 `Err`，后续所有请求没有回包；
- `server/discover`、`ping` 一律 `-32601`；
- 旧 `initialize` 把请求里的任意版本原样回显，而不是按 2025-11-25 规则回退到该路径实现的最新版本；
- 带 `2026-07-28` `_meta` 的请求被当作旧版静默服务，缺失/类型错误的 `_meta` 字段也没有 `-32602`；
- 批量数组帧、缺 `jsonrpc`、`id` 类型错误、`params` 非对象全部被吞掉（`req.get("id")?` 直接返回 `None`）。

红里本来就已经通过的两项是：帧预算常量互不相等的断言，以及“通知不回包”——后者是 R3a 已实现的行为，本票把它作为不回退的守卫，而不是伪装成本轮新发现的缺陷。

## 4. 实现

全部改动在 [crates/aitools-cli/src/mcp.rs](../../crates/aitools-cli/src/mcp.rs)（另加 `lib.rs` 的再导出）：

- **读取端**：`read_bounded_frame` 用 `fill_buf`/`consume` 逐块判定，缓冲永不超过 1 MiB；跨越上限的那一块若同时带来换行符，就只丢这一条消息、不再吞掉下一条；UTF-8 解码失败返回 `FrameRead::InvalidUtf8` 而不是 `from_utf8_lossy` 悄悄替换；`\r\n` 仍然容忍。
- **会话循环**：`serve_mcp_frames` 变成恢复循环——空行跳过、`invalid_json`/`frame_too_large`/`invalid_utf8`/`unterminated_frame` 各回一帧 `-32700` 后继续，EOF 返回 `Ok` 退出 0，读写失败返回 `Err(CliError::Io)` 立即停止；每条响应经 `write_frame` 单行写出并 `flush`。“写不出去”这条路径靠一个只允许前 37 字节写成功的 `FailingSink` 复现：断言 `serve_mcp_frames` 以 `CliError::Io`（`stdout is gone`）结束、线上恰好只有一个换行，即半帧不会被留成看起来完整的消息（模块内守卫 `spec_009_r3b_an_unwritable_stdout_ends_the_session_with_an_error`，M9 杀的就是它）。
- **写出的响应帧**：`bounded_frame` 在序列化超过 1 MiB 时换成有界的 `-32603 + response_frame_too_large`，绝不截断半帧。三个已注册工具的输出上限是 256 KiB，正常目录够不到这条保护，因此它由 `mcp.rs` 内部单元测试直接守住（见第 5 节），而不是留成无人验证的死代码。
- **请求校验与版本**：`handle_mcp_request` 先做 JSON-RPC envelope 校验（非对象/数组 → `-32600` 且 `id: null`，绝不回显不可用的 id），再按 `_meta` 判定 era：现代路径要求两个必填字段且类型正确（`-32602 + data.reason` 指明键名），不支持的版本回 `-32022 + data.supported/data.requested`，`initialize` 回 `-32601` 并指向 `server/discover`，`server/discover` 返回完整 `DiscoverResult`（`resultType`/`supportedVersions`/`capabilities`/`ttlMs`/`cacheScope: "public"`）；旧握手路径校验 `protocolVersion`/`capabilities`/`clientInfo` 并按 2025-11-25 规则回退版本。现代结果统一带 `_meta.io.modelcontextprotocol/serverInfo`。`ping` 两条路径都回 `{}`。`-32002`、`-32042` 一律不出现（有单元测试钉住）。
- **保留的 R3a 语义**：调用方自报 `approved` 仍然无效；没有本地 executor 的工具仍然 `isError: true / unsupported_capability`；三个工具的输入/输出预算与结果结构不变。

## 5. 变异证明

对 `mcp.rs` 单点注入 10 处缺陷，每次都按字节还原（`cmp` + sha256 一致，矩阵前后都是 `26d0480e…`）：

| 变异 | 致死测试数 |
| --- | --- |
| M1 跨越上限那一块带换行时不再判长 | 2（超长帧恢复 + 真实子进程） |
| M2 去掉响应帧上限守卫 | 1 |
| M3 era 判定要求 `_meta` 同时具备两个键 | 1 |
| M4 旧 `initialize` 必填成员不校验 | 1 |
| M5 `cacheScope` 改成 `private` | 1 |
| M6 不支持版本改用保留码 `-32002` | 2 |
| M7 通知按请求回包 | 4（含 R3a 子进程用例） |
| M8 批量数组改为静默丢弃 | 1 |
| M9 `stdout` 写失败被当成可恢复继续循环 | 1（模块内守卫） |
| M10 非 UTF-8 字节走 `from_utf8_lossy` 而非 `invalid_utf8` | 1 |

日志：[2026-12-09-09-r3b-mutations.txt](evidence/2026-12-09-09-r3b-mutations.txt)。绿：[2026-12-09-09-r3b-green.txt](evidence/2026-12-09-09-r3b-green.txt)（早于最后一条守卫，记 147/lib 31，文件内已标注差异）。

末态整树门禁见 [2026-12-09-09-r3b-validation.txt](evidence/2026-12-09-09-r3b-validation.txt)：fmt / 严格 Clippy / 严格 rustdoc / `cargo test --workspace` 全 exit 0（57 摘要，525 passed / 0 failed / 0 ignored），回放 6/6，审计 11/11，渲染 80/80、svelte-check 0 errors / 0 warnings、build 与 SDK typecheck exit 0。

另外做了一次脱离测试夹具的手工冒烟：用 `./target/debug/aitools mcp serve --transport stdio` 喂 5 行（`ping`、`{oops`、1,100,000 字节超长行、现代 `server/discover`、旧 `initialize`），进程 exit 0、`stderr` 零字节、`stdout` 恰好 5 条单行帧，顺序是 `{}` → `-32700 invalid_json` → `-32700 frame_too_large` → discover 结果 → `2025-11-25` 协商结果，即两条坏帧之后会话仍在服务后面的请求。命令、时间戳与读数记在该门禁日志末尾，且该二进制（03:57:44）比最终 `mcp.rs`（03:56:43）更新，跑的就是这棵树的字节。

核心 bench 的两条读数（P50=954 µs / P99=1,400 µs 与 LMDB 0/1 µs）只是同机复跑记录，不构成唤醒/RSS/安装器验收，也不放松任何预算。

## 6. 过程中的判断修正（记录而非掩盖）

- **测试自己的计数错了**：真实子进程用例第一版写了 8 条输入却断言 8 帧，但其中一条是通知（必须静默），正确答案是 7 帧。这里没有为了让断言成立而放宽任何东西，而是补一条带换行的 `ping` 加一条无换行残帧，使该用例既覆盖子进程 `ping` 回包、又以 `unterminated_frame` 收尾（8 帧）。
- **失败快取掩盖了致死范围**：`cargo test` 默认在第一个失败的测试目标就停止，导致 M6 看起来只杀 1 个测试；改用 `--no-fail-fast` 复跑后才确认它同时杀掉集成用例。凡“只杀一个”的结论都出自带该开关的复跑。
- **并发跑脚本污染了基线快照**：变异矩阵一度被同时启动两份，后台那份把正处于变异态的 `mcp.rs` 当作“原始快照”覆盖回写，于是每条变异都多算 1 次致死、M3 一度显示 `SKIPPED (anchor)`。发现方式是锚点数不匹配 + 定向 `grep`（第 330 行的 `_meta` 判定被改成 `&&`）。处置：写回 `||`、复跑确认 lib 32 / mcp_protocol 15 / mcp_execution 5 全绿，再**严格串行**重跑整张矩阵，并在矩阵前先断言快照 sha256 与预期一致。这件事写进变异日志的表头，不作为一次性事故抹掉；教训是这类“读文件—改文件—还原文件”的脚本不能并行启动，且必须校验还原后的哈希而不是假定成功。
- **`response_frame_too_large` 走不到集成层**：工具输出上限小于帧上限，纯目录响应远不足 1 MiB。没有为此扩范围（不加文件/网络工具），而是在模块内用单元测试钉住 helper。
- **无状态偏离**：本适配层不保存会话，因此无法拒绝“握手之前的旧版请求”。这一点写进规格而不是藏起来；现代客户端要确定性答案就探 `server/discover`。
- **依赖决策**： surveyed `rmcp` 3.12.1（15 个必需依赖含 tokio/futures/tracing，另有 29 个可选）后决定本票不引入——现有 CLI 路径是同步的，SDK 会把运行时和特性面一次性带进 05 号票；原始调研输出见 [rmcp 依赖调研](evidence/2026-12-09-09-rmcp-dependency-survey.txt)。未来整体迁移仍单独成票。

## 7. 已知边界与未验证项

- 单帧读取分配有上限（1 MiB 缓冲 + 一个 8 KiB `BufReader` 块），**进程级总分配预算未实现**：它需要宿主侧计量，不属于 stdio 适配层自身能承诺的范围。
- 只实现 stdio；`aitools mcp serve --transport http` 的 Streamable HTTP 仍未实现，HTTP 头帧、认证、会话恢复都不在本票。
- `tools/list` 仍只公布三个真实 executor；已安装插件、桌面上下文读取器、OS 动作没有接入，桌面审批桥接、审计收据、事务式 undo 同样没有。
- 没有用真实外部 MCP 客户端（Claude Code / Gemini CLI / Cursor）跑过端到端验收，本票的“真实”指的是真实 `aitools mcp serve` 子进程 + 真实 stdin/stdout 帧。
- 三项原生验收继续 BLOCKED，解阻条件与节点 8 相同，未因本票变化：
  1. **签名 WebKit 验收** — 需要一台可产生有效签名身份的开发机（当前本机枚举到的有效身份为 **0**）以及授权的 notarization/打包步骤；在此之前不得声称“已原生验证”。
  2. **物理键盘 / IME 验收** — 需要真实硬件输入会话与用户在场操作；自动化夹具只能证明协议与状态机，不能替代。
  3. **唤醒/RSS/安装器预算验收** — 需要安装到 `/Applications` 并测量运行时；该动作以及 TCC 授权均超出本轮授权，TCC 仍是**未测量**，既不是“通过”也不是“拒绝”。

## 8. 下一步

任务 05 关闭后，todo 顺序里的任务 04（审批收据/撤销语义）与任务 06（渐进发现）仍分别被“真实宿主执行器 + 收据落盘设计”和任务 04 阻塞；任务 07 的剩余勾选项依赖上述三项原生验收所需的外部授权。可在授权内继续的是：把 `server/discover` 的版本与目录结果接入 `docs/verification` 的外部 Agent 验收清单，以及为 stdio 适配层补一条 `--transport` 明确失败提示（当前 http 分支的行为需要复核后再定）。
