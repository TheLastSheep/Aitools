# 节点 10 · SPEC-009-R3c：外部 Agent 验收清单落地（2026-12-09）

- **仓库 / 分支：** `/Users/harris/Desktop/aitools` · `codex/compat-gaps` · 基线提交 `f941d59`（节点 9）
- **对应任务：** [05 有界协议入口及版本兼容](../design/agent-native-execution-issues/05-protocol-boundary.md)
- **规格：** [SPEC-009-R3c](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)（版本 1.2.0 → 1.3.0）
- **本轮范围：** 新增外部客户端形态的验收清单与锁步一致性用例；`crates/aitools-cli/src/mcp.rs` **一个字节都没改**（前后 sha256 均为 `26d0480e…`）。没有实现 HTTP/Streamable HTTP，没有安装或配置任何第三方 MCP 客户端，没有触碰真实用户 profile，没有新增第四个工具。

## 1. 结论

节点 9 留下的那句"可在授权内继续的是：把 `server/discover` 接入外部 Agent 验收清单"现在有了可执行载体：**29 项 `automated` / 4 项 `source-only` / 9 项 `blocked`** 的清单文件（[mcp-external-agent-acceptance.md](../verification/mcp-external-agent-acceptance.md)），每项都给字面请求帧、字面结果与复跑方式；支撑它的是新的 `crates/aitools-cli/tests/mcp_client_conformance.rs`——5 个用例以**一请求一回答**的形态驱动真实 `aitools mcp serve` 子进程，CLI crate 由 **148 → 153** 个测试、工作区由 **525 → 530**（58 个结果摘要，0 failed / 0 ignored）。清单不再是"协议已验证"的形容词，而是可分层的证据：能跑绿的 29 项、只在源码里成立的 4 项、需要用户授权的 9 项。10 处单点变异全部致死（其中 V1 让 5 个用例在 10 秒应答超时上集体失败），五处说法被改判（两处是测试预期错、三处是取证/清单写错），预算可达性改为实测数字。三项原生验收继续保持 BLOCKED，口径与节点 9 一致。

## 2. 为什么要"能跑的清单"，而不是又一篇文档

`docs/` 里此前没有任何外部 Agent 的 MCP 验收清单（`docs/verification/` 只有 ZTools 相关四篇）。这意味着"R3b 已验证"只存在于测试文件名和进度文档里，任何人按 README 接客户端时仍然要重新猜：先 `initialize` 还是先 `discover`？`_meta` 缺一个键会怎样？通知要不要等回包？超长输入是协议错误还是结果？

所以清单的写法被钉成三条硬要求，并写进规格条款：每一项必须有 (a) 客户端发出的字面帧、(b) 证明该项成立的字面结果、(c) 明确 `automated` / `source-only` / `blocked` 三态之一；文档里的说法不构成验证状态；`source-only` 与 `blocked` 不得计入"通过"。第 4 条属于本节点的方法论收获：**给客户端的操作指令本身也必须是字面帧**——我初稿写的"先发一帧裸 `server/discover` 探测版本"就是错的，见第 4 节。

## 3. 落地内容

### 3.1 锁步一致性用例（`tests/mcp_client_conformance.rs`）

与节点 9 的 `tests/mcp_protocol.rs` 的差别是交互形态，而不是断言强度：旧用例批量写入若干行再一次性读回全部帧，新用例持住 `stdin` 不关闭，发出第 *N* 条请求后**必须读到属于第 *N* 条的单行回答**（10 秒超时）才写第 *N+1* 条。每个 `McpClient` 是一个独立子进程 + `LineWriter<ChildStdin>` + 后台读线程 + `mpsc::Receiver::recv_timeout`，会话结束时断言：exit 0、无迟到帧、`stderr` 不含任何 JSON-RPC 帧。

五个用例分别是：现代会话（discover → 目录 → 编解码 → 通知静默 → ping 只追加 serverInfo → 空 stderr）、旧握手会话（2025-11-25 协商、顶层 serverInfo、`_meta` 缺席、请求 `2026-07-28` 仍回退）、版本探测与恢复序列（`2099-01-01` → `-32022` 且给出 supported/requested、现代 `initialize` → `-32601 handshake_removed`、裸 discover → `-32601 unknown_method`、只带 `progressToken` 的 `_meta` 继续走旧路径、缺 capabilities → `-32602` 且 `data.reason` 指明键名）、预算与失败语义（64 KiB+1 → `input_too_large` 且**无** JSON-RPC code、未列出工具 → `-32602`、自报 `approved` → `invalid_arguments`、裸 `ping` 的旧信封、>1 MiB 帧 → `frame_too_large` 后会话仍可用）、两个客户端交错读写不共享状态。

### 3.2 清单文件

清单除逐项合同外，还写入了接入顺序（§3）、本节点纠正的说法（§5）、`blocked` 半区的解阻条件表（§6）与复跑命令（§7）。条目口径写进清单 §2：**一个编号算一项**，所以 §4.2 的 B2/B3/B4 是三项共用一张表格行、§4.3 的 C8b 是 C8 的子例不单列。分组计数为 §4.1 8 项（7 `automated` / 1 `blocked`）、§4.2 11 项（8 / 1 / 2）、§4.3 11 项（10 / 1 / 0）、§4.4 6 项（4 / 2 / 0）、§6 6 项（全 `blocked`），合计 **42 项 = 29 / 4 / 9**。这组数字不是手算：脚本逐条抽取每个加粗条目的编号与状态标签后与表格比对，四组全部一致（见验证日志的对齐段）。比对本身又抓出一处我自己的写法不一致：初版表格的 B 行把 `B2/B3/B4` 当一项、C 行把 `C8b` 当独立项，同一张表用了两种口径，而合计行 29/4/9 是对的。已统一成编号口径（B=8、C=10），条目状态标签一个没改。`server/discover` 在清单里的角色被明确为**唯一确定性版本探测入口**，并且标注它是 era-scoped 的：现代路径服务它、旧路径回 `-32601`，所以探测帧必须自带两个 `_meta` 键。

## 4. 判错并改判的四处 + 一处表格口径（改的是断言与文档，不是实现）

1. **未列出的工具不是 `isError/unsupported_capability`，而是协议级 `-32602 Unknown tool name`。** 我按 R3a 的语义预期了工具级失败；真实子进程回了 `-32602`。核对 MCP 错误码表后确认实现正确：只有指向**已注册**工具的调用失败才是 result，指向不存在工具名是协议错误。改断言、加注释，并把 `unsupported_capability` 在清单里降级为 `source-only`（当前目录里三个工具都有 executor，真实客户端拿不到该分支）。
2. **裸 `ping`（无 `params`）不是现代信封。** 曾预期它也带 `_meta.serverInfo`；实测是 `{"id":900,"jsonrpc":"2.0","result":{}}`。era 判定只看 `_meta`，这是既有合同，改的是我的预期。
3. **"超长帧"第一轮用了 1,000,060 字节。** 1 MiB = 1,048,576 字节，这条帧合法，服务端正常回答 `ping`。换成真正超限的帧才拿到 `frame_too_large`，实录文件里两段都保留。
4. **清单初稿让客户端"裸发 `server/discover` 探测版本"。** 这正是 A4/A6 合同禁止的写法，客户端只会拿到看不出原因的 `-32601`。改为带 `_meta` 的探测帧，并在实录文件补了 A/E 两段前后对照。

5. **清单 §2 表格的 B、C 两行汇总口径不一致。** B 行把 `B2/B3/B4` 合并计 1 项、C 行把 `C8b` 单列 1 项，合计行 29/4/9 反而是对的。统一为"一个编号算一项"（B=8、C=10），并用脚本逐条抽取编号与状态标签复核四组，结果全部与表格一致。条目状态标签一个没改，改的是汇总单元格。

第 3、4、5 条是取证与文档层面的错误，不是实现缺陷；它们被记录在证据文件表头与清单 §5，而不是改写 capture 让它看起来一次就对。

## 5. 变异证明

对 `mcp.rs` 注入 10 处单点缺陷，严格串行、每步 `cmp` + sha256 校验还原（矩阵前后 `26d0480e…` 一致），命令统一带 `--no-fail-fast`：

| 变异 | 总致死 | 其中 R3c |
| --- | --- | --- |
| V1 响应帧丢掉换行分隔符 | 14 | 5（全部超时） |
| V2 `cacheScope` → `private` | 2 | 1 |
| V3 `ttlMs` → 0 | 2 | 1 |
| V4 现代结果不再携带 serverInfo | 5 | 3 |
| V5 把 serverInfo 挪到旧信封 | 12 | 4 |
| V6 通知按请求回包 | 6 | 2 |
| V7 旧握手回显现代版本 | 5 | 2 |
| V8 版本错误丢掉 supported 列表 | 3 | 1 |
| V9 未列出工具改答 `-32601` | 2 | 1 |
| V10 关掉 64 KiB 输入预算 | 2 | 1 |

日志：[2026-12-09-10-r3c-mutations.txt](evidence/2026-12-09-10-r3c-mutations.txt)。

**V1 是这个套件存在的理由。** 节点 9 的批量读回风格下，"响应没分帧"只会表现为断言失败；而真实客户端是写完就等，缺分隔符就是死锁。V1 之后 conformance 目标报 `finished in 10.02s`、5 个用例全部超时——这才是客户端视角的属性。反过来说，**`writer.flush()?` 被排除在变异之外**：`std::io::stdout()` 本身就是 `LineWriter`，删掉显式 flush 不改变任何可观察行为，把它当被测属性会制造假证据。这条判断也写进了清单 C8。

绿灯运行：[2026-12-09-10-r3c-green.txt](evidence/2026-12-09-10-r3c-green.txt)（conformance 5/5 in 1.16 s；lib 32 / mcp_protocol 15 / mcp_execution 5 不回退）。

## 6. 预算可达性改为实测

清单要求"可达性必须声明，不能靠暗示"。用同一棵树构建的二进制（sha256 `173b727a…`，04:16:07 构建）跑了 `tools/call` 放大实验：

| 形态 | 输入字节 | 结果文本 | 整帧 | 预算占用 |
| --- | --- | --- | --- | --- |
| `json_format` on `[1,1,…]` | 65,535 | 163,837 | 426,202 | 结果 0.625 / 帧 0.406 |
| `json_format` on `[{},{}…]` | 65,536 | 131,072 | 327,906 | 0.500 / 0.313 |
| `base64_encode` 于 64 KiB | 65,536 | 87,384 | 174,992 | 0.333 / 0.167 |

输入边界同时被钉住：65,536 字节接受、65,537 字节回 `input_too_large`。因此 `MAX_OUTPUT_BYTES`（256 KiB）截断、`-32603 / response_frame_too_large` 守卫与 `unsupported_capability` 三条在**当前三工具目录**下真实客户端不可达，清单记为 `source-only`，由节点 9 的模块内单元测试守住；不写成"已对客户端验证"。数据与脚本记录在 [实录与预算文件](evidence/2026-12-09-10-r3c-transcripts.txt)。

## 7. 已知边界与 BLOCKED 半区

- **没有接入任何第三方 MCP 客户端。** Claude Code / Codex / Gemini CLI / Cursor 的实际连接需要安装软件或修改真实用户配置，超出本轮授权，因此这 4 项 + `ttlMs` 是否被客户端遵守 + HTTP 共 6 项记 `blocked`，解阻条件与"到位后如何记录"逐条写在清单 §6 的表里。绿色脚本的含义只有"清单钉住的协议面已被机器验证"。
- **`stdout` 写失败的进程级证据仍缺。** 本沙箱拒绝把 `stdout` 重定向到 `/dev/full`，该路径继续只由模块内守卫 `spec_009_r3b_an_unwritable_stdout_ends_the_session_with_an_error` 覆盖，清单 C11 标 `source-only` 而不是伪造真实进程证据。
- **进程级总分配预算未实现**（需宿主侧计量），清单不包含"整会话内存上界"项，也不暗示它已通过。
- 三项原生验收继续 BLOCKED，解阻条件与节点 9 完全相同，未因本票变化：**签名 WebKit 验收**（本机有效签名身份 **0**，需可产生有效身份的开发机及授权打包/公证）；**物理键盘 / IME 验收**（需真实硬件输入会话与用户在场）；**唤醒 / RSS / 安装器预算验收**（需安装到 `/Applications` 并测量运行时；TCC 仍是**未测量**，既不是"通过"也不是"拒绝"）。

## 8. 门禁与下一步

全套门禁见 [2026-12-09-10-r3c-validation.txt](evidence/2026-12-09-10-r3c-validation.txt)：`cargo fmt --all --check`、严格 Clippy、严格 rustdoc、`cargo test --offline --workspace --no-fail-fast`、逐文件回放循环、逐目录审计循环、渲染端、`svelte-check`、build、SDK typecheck、bench 全部 exit 0；工作区 **530 passed / 0 failed / 0 ignored**，**58** 个结果摘要（节点 9 为 525 / 57），CLI **153**（lib 32、`mcp_protocol` 15、`mcp_client_conformance` 5、`mcp_execution` 5），回放 **6/6**、审计 **11/11**、渲染 **80/80**、`svelte-check` 0 errors / 0 warnings、bench 同机复跑 **P50=968 µs / P99=1,377 µs** 与 LMDB **0/1 µs**（只是读数记录，不构成唤醒/RSS/安装器验收，也不放松任何预算）。Clippy 的 6 行 warning 仍是既有的 manifest 噪声（未使用的 `enigo` / `xcap` 工作区依赖与 `workspace.package.version`），`-D warnings` 针对 crate 代码 exit 0。

一个必须记下的门禁自身缺陷：日志里第一次渲染端读数用了 `pnpm --filter @aitools/renderer-svelte test`，而该包 `package.json` 只有 `dev` / `build` / `check` 三个脚本，pnpm 在 `--filter` 模式下遇到不存在的脚本**静默 exit 0** 且零输出——这会把"没跑任何测试"写成"渲染门禁通过"。该无效读数保留在日志中，真实门禁 `node --test tests/*.test.ts` 随后重跑得到 80/80。教训：门禁脚本里每条命令都必须留下可核对的读数（测试条数或输出字节数），只看 exit code 不够。

两件授权内可继续的事，本节点做完第一件、第二件留作节点 11：

- 任务 04（审批收据/撤销语义）与任务 06（渐进发现）仍分别被"真实宿主执行器 + 收据落盘设计"与任务 04 阻塞。节点 10.5 给出两者的**最小可行设计**（收据版本化合同、身份字段、保留与脱敏、幂等重试；分页/发现合同与收据/schema 版本绑定），再决定是否实现。
- `aitools mcp serve --transport http` 的失败提示是否明确：复核结论是**不够明确**——拒绝本身有效（exit 1、`stdout` 无字节），但诊断没有说明支持集合、没有说明 HTTP 从未实现，`--help` 也未列出可接受值；而 SPEC-009-R3 自己写着 `--transport <stdio|http>`，这是规格与实现的真实矛盾。节点 11（SPEC-009-R3d）按"先红后绿 + 变异"处理，且不改变接受/拒绝语义。
