# 节点 12 · SPEC-009-R3e：`tools/list` 分页、按身份排序、游标随目录指纹失效（2026-12-09）

- **仓库 / 分支：** `/Users/harris/Desktop/aitools` · `codex/compat-gaps` · 基线提交 `dc44cba`（节点 11）
- **对应任务：** [06 渐进式发现](../design/agent-native-execution-issues/06-progressive-discovery.md) 的 **06a** 切片（发现 / 分页合同）。06b（"描述变了就让旧批准失效"）继续阻塞在收据工作之后。
- **规格：** [SPEC-009-R3e](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)。节点 13 纠正：本行原先写"版本 1.4.0 → 1.5.0"，但 `407118a` 里 `SPEC-009` 的 `Version:` 行仍是 **1.4.0**——那次提交只加了 §5 变更记录与条款，版本号从未落到文件；节点 13 直接把规格推到 1.6.0 并在此留下纠正痕迹，而不是回溯伪造一个 1.5.0。
- **本轮范围：** 只改 `crates/aitools-cli/src/mcp.rs`（分页、目录指纹、游标校验、modern 结果的缓存语义），扩充既有的 `crates/aitools-cli/tests/mcp_protocol.rs`（4 个用例）与 `crates/aitools-cli/tests/mcp_client_conformance.rs`（1 个真实子进程用例），以及规格 / 清单 / 索引文档。**没有**实现 `notifications/tools/list_changed`，**没有**把 `descriptorVersion` 放上线面，没有新增工具，没有安装任何第三方 MCP 客户端，没有触碰真实用户配置或 TCC。

## 1. 结论

任务 06 之前在本仓库是**完全缺席**的：`tools/list` 一次性吐出生成时的全部工具，没有 `nextCursor`、没有任何缓存语义、没有目录身份，条目顺序实际取决于 `TEXT_TOOLS` 数组与 `ToolRegistry` 的声明顺序。本节点把它换成协议自己的分页形状加一条身份合同，并让游标**会过期**：

- 排序键是 `tool_id = source_tag + '\u{0}' + name` 的字典序，不再是声明序；
- 每页上限 `MAX_TOOLS_PER_PAGE = 64`，且**不超限就干脆不出现 `nextCursor`**（不是空字符串），所以今天 3 工具目录对客户端仍然一样简单；
- 游标是 base64url（无填充）的 `u32 小端 offset ‖ 目录指纹前 8 字节`，因此"目录换过了"与"你翻页翻过头了"能被区分，三种拒绝各自带 `data.reason`；
- modern 结果补上 `resultType` / `ttlMs` / `cacheScope`，并把聚合指纹发布在 `result._meta["io.aitools/catalogFingerprint"]`。

实测数字：**10** 个 R3e 用例全绿（5 个模块内、4 个 `mcp_protocol`、1 个真实子进程锁步），CLI crate **159 → 169**，lib 目标 **32 → 37**，`mcp_protocol` **15 → 19**，conformance **5 → 6**，`mcp_execution` 保持 **5**，工作区 **536 → 546 passed / 0 failed / 0 ignored**；真实 modern `tools/list` 帧从 **959 → 1071 字节**（远未触及 1 MiB 帧上限）。红→绿是 **4 failed / 1 passed → 全绿**。10 处单点变异 **10/10 致死**，矩阵前后 `mcp.rs` 都是 `345595290f…`。清单条目 **42 → 46 = 32 `automated` / 5 `source-only` / 9 `blocked`**。三项原生验收与 04b/06b 继续 BLOCKED，未做任何"看起来通过"的处理。

## 2. 合同落在哪些字段上（逐条前后对照）

| 面 | 本节点之前（HEAD `dc44cba` 实测） | 现在（同一棵树实测） |
| --- | --- | --- |
| 请求分页 | `params.cursor` 被完全忽略 | 读取并校验；缺失或 `null` = 第一页 |
| 结果续页 | 只有 `tools` | 更多条目时给 `nextCursor`，否则**该成员不存在** |
| 结果顺序 | 声明序（`TEXT_TOOLS` 数组序） | `tool_id` 字典序，与声明序解耦 |
| 目录身份 | 无 | `result._meta["io.aitools/catalogFingerprint"]`（modern） |
| 缓存语义 | 无 | `resultType: "complete"`、`ttlMs: 300000`、`cacheScope: "public"`（modern） |
| Legacy 形状 | `tools` only | 仍 `tools`（+ 必要时 `nextCursor`），**不**掺缓存成员 |
| 非法游标 | 静默当第一页 | `-32602` + `data.reason = "invalid_cursor"` |
| 指纹不符 | 概念上不存在 | `-32602` + `stale_cursor`，绝不降级成第一页或空页 |
| 越界偏移 | 概念上不存在 | `-32602` + `out_of_range_cursor`，绝不返回空列表 |
| 每页规模 | 无上限 | 64 |

条款还写明：SPEC-009-R3a/R3b 已有的四条字节预算、可执行性过滤、通知静默、版本 / era 行为一律不变；Top-K 提示词检索继续不进协议面——`tools/list` 只回答"可执行目录"。

## 3. 为什么游标里要放 8 字节指纹前缀，而不是只放 offset

只放 offset 的游标会制造两种**静默**错误，而目录列表最怕的就是静默：目录换过之后拿旧游标接着翻，客户端看到的是一条合法的短页或空页，于是它推断"目录变小了 / 已经列完"，把缺失的那批工具永久丢掉。把目录身份折进游标，服务端就能把"目录换过了"如实报成 `stale_cursor`，让客户端重启发现流程而不是相信一次截断。

三种拒绝必须分开，因为客户端动作不同：`invalid_cursor` 是自己实现错了；`stale_cursor` 要重新从第一页开始列；`out_of_range_cursor` 是并发删除或客户端自己算错了终点。`out_of_range` 也**不**返回空列表——空列表在协议里的含义是"到底了"。

前缀取 8 字节（16 个 hex 字符里的前 8 个原始字节）而不是整段摘要，是为了让游标固定 12 字节、可读、可打印；完整指纹仍在 `_meta` 里发布，客户端想自己比对随时可以。`stale` 判定用的是当前目录的指纹前缀，因此任何影响 `tool_id` 或 `descriptor_version` 的改动都会让旧游标作废——这正是 M2（指纹忽略 `descriptor_version`）必须致死的原因。

## 4. `descriptor_version` 用 canonical JSON，并且拿独立实现交叉验证过

`descriptor_version` = 对 `{"description","inputSchema","name"}` 做 canonical 紧凑、键排序 JSON 后取 SHA-256 前 16 个 hex；`catalog_fingerprint` = 对按序的 `tool_id + ':' + descriptor_version` 行以 `\n` 连接后取同样长度的摘要。canonical 化复用 `aitools_ai::harness::canonicalize_json`（BTreeMap 侧重建），所以键序与浮点/数组表示是确定的。

关键前提写进了条款：本 workspace 的 `serde_json = "1"` **没有开 `preserve_order`**，因此 `Value::to_string()` 也是键排序输出，Rust 字节与 python `json.dumps(obj, sort_keys=True, separators=(',',':'), ensure_ascii=False)` 一致。若将来有人开这个 feature，指纹会变——这是条款要显式钉住的风险，不是实现细节。

交叉验证不是自证：先用 python 独立算出三套目录的指纹，再让 Rust 实现去命中同样的字面量。

| 目录 | 独立推导（python） | Rust 实测 | 用途 |
| --- | --- | --- | --- |
| fixture（`tests/mcp_protocol.rs` 的 3 工具） | `0964d40d90549b3d` | 相同 | 协议用例的 golden 游标 |
| live（`TEXT_TOOLS` + `builtin_registry()`） | `5fec203a9aedc4e6` | 相同 | 真实子进程锁步用例 |
| mixed（5 个来源、跨 `source_tag` 边界） | `0875a910a3f15be0` | 相同 | 模块内排序 / 版本用例 |

这里有一次**差点写错的期望值**值得记下来：初稿把 live 用例的指纹也填成 fixture 值，红日志显示 live 目录带的是长描述与 `maxLength: 65536`，两套输入本来就不同——如果照初稿实现完，这条用例会永久留下一个假期望。两个值都保留并在测试注释里说明为什么不同。

## 5. 测试与被测面

10 个用例，覆盖分三层，每层负责不同的"这句话只有这层能证"：

- **模块内 5 个**（`mcp.rs` 的 `mod tests`）：`…_orders_the_catalog_by_tool_id_and_pins_descriptor_versions`、`…_pages_a_large_catalog_without_loss_or_repetition`（130 条 → 64/64/2，恰好 3 页、无重复无遗漏）、`…_a_server_issued_cursor_replays_to_the_next_page`、`…_a_changed_catalog_invalidates_its_own_cursor`、`…_an_offset_beyond_the_last_entry_is_refused`。多页遍历只能在这层覆盖（原因见 §7），而这层重放的游标一律是**服务器签发的**——先取上一页的 `nextCursor` 再喂回去，绝不用被测逻辑自己算一个游标，否则就是拿实现断言实现。
- **`mcp_protocol.rs` 4 个**：帧级别的缓存成员、legacy 形状不变、非法游标不得降级成第一页、指纹不符必须报 `stale_cursor`。这些走的是 `handle_mcp_request` 公共入口，游标帧是手写的（`modern()` 辅助函数会往 `_meta` 注入，而 `cursor` 属于 `params`）。
- **`mcp_client_conformance.rs` 1 个**：真子进程锁步，断言 3 工具目录**一页答完且不带 `nextCursor`**，随后用服务端刚发布的指纹现造越界游标、用外来指纹造 stale、用 `"%%%"` 造 invalid，三种 `-32602` reason 各自出现，且错误之后 `tools/list` 与 `tools/call` 仍然正常、`stderr` 为空。

## 6. 红 → 绿

红是在**未修改的 `mcp.rs`** 上跑的，日志顶部留了工作树与 HEAD 一致的证明：`sha256 crates/aitools-cli/src/mcp.rs = 26d0480edb4af96b…`。结果 `4 failed / 1 passed`：

- `…_tools_list_advertises_the_cache_contract_and_fingerprint`、`…_a_foreign_fingerprint_cursor_is_reported_as_stale`、`…_malformed_cursors_are_invalid_cursor_not_page_one` 失败在旧适配器把一切当第一页、且结果里没有缓存成员；
- live 锁步用例的 panic 里原样留着旧帧：`left: Null / right: "complete"`，那帧只有 `tools` 与 `io.modelcontextprotocol/serverInfo`；
- 唯一通过的是 `…_a_legacy_tools_list_keeps_the_2025_shape`——条款要求 legacy 结果保持 `tools`-only，本节点不该动它，红的时候它就是绿的。如果这一条也红，说明断言里混进了无关属性。

日志：红 [2026-12-09-12-r3e-red.txt](evidence/2026-12-09-12-r3e-red.txt)，绿与实测表面 [2026-12-09-12-r3e-green.txt](evidence/2026-12-09-12-r3e-green.txt)（含 python 推导块、真实子进程的三 reason 逐帧转录、以及帧字节数 959 → 1071）。

## 7. 变异矩阵：10/10 致死，以及三处脚本侧失误

对 `mcp.rs` 注入 10 处单点缺陷，严格串行、唯一锚点（锚点数 ≠ 1 即中止）、每步确认文件哈希真的变了、跑完还原并复核 sha256；命令统一 `cargo test --offline --no-fail-fast -p aitools-cli --lib --test mcp_protocol --test mcp_client_conformance`。基线、每步还原后、收尾再读一次，都是 `345595290f3d273d…`。

| 变异 | 注入语义 | 致死 |
| --- | --- | --- |
| M1 | 取消排序（声明序泄漏） | 2 |
| M2 | 指纹忽略 `descriptor_version`（改描述不可见） | 4 |
| M3 | 从不比对游标里的指纹前缀 | 4 |
| M4 | 游标长度只做下限判断 | 1 |
| M5 | 越界 offset 当空页返回 | 2 |
| M6 | 非法 / stale 游标静默回到第一页 | 5 |
| M7 | 反转 era 判定：缓存成员落到 legacy 结果 | 6 |
| M8 | 每页都广告 `nextCursor` | 6 |
| M9 | 页上限改成 2 | 10 |
| M10 | 游标 offset 改成大端编码 | 2 |

日志：[2026-12-09-12-r3e-mutations.txt](evidence/2026-12-09-12-r3e-mutations.txt)（含每条锚点原文与致死用例名，脚本全文附在末尾）。三处失误都是**脚本**的错，不是实现的错，全部原样记录在日志里而不是改写结论：

1. **第一轮漏了 `--no-fail-fast`。** cargo 在第一个失败目标就停，致死数被系统性低估：M2 报 2 实际 4、M3 报 2 实际 4、M5 报 1 实际 2、M6 报 2 实际 5、M8 报 3 实际 6、M9 报 2 实际 10。清单 §7 早就把这条写成必需，第一轮仍然漏了——这正是用户要求"把 §7 做成可执行门禁脚本"的直接理由（节点 13）。
2. **失败用例名的抽取正则太窄。** 只匹配 `^test spec_...`，漏掉 lib 目标里的 `mcp::tests::spec_...`，于是一批步骤显示 `killed_by=[]` / `NO-NAME`，而那一步其实是红的（`exit=101`）。正则放宽为 `^test (\S+) \.\.\. FAILED` 后名字齐全。
3. **M7 原本是等价替换。** 在只有两个变体的 `Era` 上，`era != Era::Legacy` 与原来的 `era == Era::Modern` 是同一个条件，所以那轮 M7 显示 `SURVIVED`（`exit=0`）。这不是"测试不够强"，是**注入没有改变行为**，按非变异剔除；换成真正取反 era 判定后致死 6 项，其中 3 项是节点 9/10 的既有信封用例。这条判断写进日志，避免下一个读的人去"修测试"。

## 8. 可达性边界（把话说准，而不是把覆盖说满）

- **多页遍历在公共 / 子进程接缝上不可达。** `is_executable` 只放行 `TEXT_TOOLS`，live 目录就是 3 个工具，因此从外面**无法**驱动一次真实的两页翻页。所以清单 B15 标 `source-only`，遍历完整性由模块内用例负责。这不是"用单测凑数"：这条合同的正确性今天只能在这个层面被证明，而能对外证明的部分（单页、三种拒绝、错误后可恢复）都放在真子进程里。
- **顺序合同同样有外部盲区。** M1 只杀到模块内用例，因为 3 工具单源目录的声明序恰好等于标识序——帧上看不出区别。这条写在清单 B1 的注记里，不包装成"客户端已验证"。
- **`notifications/tools/list_changed` 未实现，且当前形态下无法实现。** 本适配器声明的是 `capabilities: {"tools": {}}`，没有 `listChanged`；该通知还额外要求客户端先做 `subscriptions/listen` 订阅。已作为偏差写进清单 §8，没有在任何地方声称支持。
- **`descriptor_version` 不上线。** 线上只发布聚合指纹；把每工具版本钉在协议面上是 06b 的工作，且需要收据合同来消费它。
- **页上限不是帧保证。** 64 条只是规模闸；若某页序列化超过 `MAX_FRAME_BYTES`，仍走既有 `-32603` 有界错误路径。

## 9. BLOCKED 半区（未做任何伪造处理）

- **06b：**"描述变了就让旧批准失效"需要收据可查，收据落盘设计尚未落地 → 继续 `blocked`，解阻条件写在 [06 票](../design/agent-native-execution-issues/06-progressive-discovery.md)。
- **04b / 收据落盘：**任务 04 的 CLI 侧收据是下一个节点（04a，先补条款定收据目录与保留策略）。
- **清单 9 项 `blocked`** 不变，包括第三方 MCP 客户端联调（需要安装软件或改真实客户端配置）、`ttlMs`/`cacheScope` 是否被真实客户端遵守、Streamable HTTP、`resources/read`。
- **三项原生验收继续 BLOCKED**，口径与节点 9/10/11 逐字相同：**签名 WebKit**（本机枚举到的有效签名身份为 **0**，需要能产生有效身份的开发机与授权的打包/公证）；**物理键盘 / IME**（需要真实硬件输入会话与用户在场）；**唤醒 / RSS / 安装器预算**（需要安装到 `/Applications` 并测量运行时；TCC **未测量**——既不是"通过"也不是"权限拒绝"，本轮没有任何 TCC 动作）。

## 10. 门禁数据与下一步

最终树门禁（[2026-12-09-12-r3e-validation.txt](evidence/2026-12-09-12-r3e-validation.txt)）：`fmt_exit=0`；严格 Clippy（`-p aitools-cli --all-targets --all-features -- -D warnings`）`exit=0`，4 行 warning 全部是既有 manifest 噪声（未使用的 `enigo`/`xcap` 工作区依赖与 `workspace.package.version`）；严格 rustdoc `exit=0` 且 `doc_unresolved_or_error_lines=0`；`cargo test --offline --workspace --no-fail-fast` **546 passed / 0 failed / 0 ignored**（59 个结果摘要）；逐目标复跑 `mcp_client_conformance` **6/0/0**、`mcp_protocol` **19/0/0**、`mcp_execution` **5/0/0**、lib **37/0/0**，完整 `-p aitools-cli --all-features` **169 passed / 0 failed**（20 摘要）且日志里 10 个 `spec_009_r3e_*` 全为 `ok`。逐文件回放 **6/6**、逐目录审计 **11/11**、渲染 **80/80**（`node --test tests/*.test.ts`）、`svelte-check` **0 errors / 0 warnings**、build exit 0（791 ms）、SDK typecheck exit 0（真实编译器 `tsc 5.9.3`）、bench exit 0（`1200-feature search: P50=987us, P99=1456us`，LMDB `P50=0us / P99=1us`，同机记录，不构成唤醒/RSS/安装器验收）、`git diff --check` 干净、HEAD 上 **0 个 tag**（既有 `v1.0.0`、`v1.0.0-rc.1` 未动）。

清单条目重算也在这份日志里，并且**第一轮重算脚本是错的**：id 捕获组只取了共享行 `**B2/B3/B4 · …**` 的第一个编号（B3/B4 漏计），而 §6 的六项 `blocked` 是表格行 `| E1 | …` 而非粗体行（整段漏计），于是报出 44 项 / `automated` 31。修正后与文档 §2 的摘要表逐项吻合：**46 项 = 32 `automated` / 5 `source-only` / 9 `blocked`**，按节 A 8（7/0/1）、B 15（11/2/2）、C 11（10/1/0）、D 6（4/2/0）、E 6（0/0/6）。同一份日志还留下三处**门禁脚本自身**的读数缺陷：渲染层计数用了错的 grep 前缀（本机 Node 报 `ℹ tests 80` 而非 `# tests`）；`npx --no-install tsc --noEmit` 命中的是 npm 的占位程序（"This is not the tsc command you are looking for"）却 `exit=0`——705 字节的输出才是破绽，这与节点 10/11 记下的 `pnpm --filter … test` 假绿是同一类问题；审计循环只认 `aitools.manifest.json`，静默跳过三个带 legacy `plugin.json` 的夹具，把 11 报成 8。四条都在日志里原样保留并附复跑读数，处置口径不变：**每条门禁命令必须留下可核对读数（条数或字节数），只看 exit code 不够**。这正是下一个节点要把 §7 变成可执行门禁脚本的理由。

下一步（授权内）：节点 13 把清单 §7 的复跑命令做成仓库内可执行门禁脚本（每步留读数、对空操作命令报警、修正渲染层那条假绿命令），并给脚本本身做自测；节点 14 做 04a（先补 SPEC 条款定收据目录与保留策略，再实现 CLI 侧收据、隔离临时目录）。三项原生验收与 04b/06b 继续保持 BLOCKED 并写解阻条件。
