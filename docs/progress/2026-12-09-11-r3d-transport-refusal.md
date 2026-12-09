# 节点 11 · SPEC-009-R3d：`--transport` 在解析期就拒绝非 stdio，并把支持集合写进帮助（2026-12-09）

- **仓库 / 分支：** `/Users/harris/Desktop/aitools` · `codex/compat-gaps` · 基线提交 `6589692`（节点 10）
- **对应任务：** [05 有界协议入口及版本兼容](../design/agent-native-execution-issues/05-protocol-boundary.md)（本节点关掉其中"传输提示"这一项；HTTP 传输本身仍是独立票）
- **规格：** [SPEC-009-R3d](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)（版本 1.3.0 → 1.4.0，同时改写 R3 标题面）
- **本轮范围：** 只改 `crates/aitools-cli/src/main.rs` 的 `mcp serve` 参数定义与分派注释，新增 `crates/aitools-cli/tests/cli_transport_refusal.rs`（6 个真实子进程用例），以及规格/清单/索引文档。**没有实现 HTTP 或 Streamable HTTP**，`crates/aitools-cli/src/mcp.rs` 一个字节都没改（`26d0480e…` 与 HEAD 一致），接受/拒绝集合本身不变，没有安装任何第三方 MCP 客户端，没有触碰真实用户配置。

## 1. 结论

用户要求的第 2 件事——复核 `--transport http` 分支的失败提示是否明确——答案是**不明确**，而且问题不在措辞，在于拒绝发生的位置。旧实现是解析成功之后由 `main` 的分支返回 `Err("unsupported transport 'http'; use stdio".into())`：因为 `fn main() -> Result<(), Box<dyn Error>>` 用 `Debug` 打印错误，用户看到的是 `Error: "unsupported transport 'http'; use stdio"`，退出码 **1**。五条具体缺陷：引号形态读起来像内部故障而不是用法错误；退出码 1 与真正的运行时失败混在一起（而 `--transport` 不给值这种同类用法错误已经是 2）；没有说明可接受集合；没有说明 HTTP 是"还没实现"而不是"你拼错了"；`--help` 里只有 `[default: stdio]`，接入者必须先猜错一次才知道边界。同时 [SPEC-009-R3](../specs/SPEC-009-cli-mcp-skills-and-dsh.md) 的标题面写着 `--transport <stdio|http>`，规格在广告一个会被 CLI 拒绝的值。

处置是把边界交给参数解析器：`#[arg(long, default_value = "stdio", value_parser = PossibleValuesParser::new(["stdio"]), help = …)]`。现在 `--transport http` 得到 `error: invalid value 'http' for '--transport <TRANSPORT>'` + `[possible values: stdio]`，退出码 **2**，**stdout 零字节**，且 `mcp serve --help` 直接写明"只有 `stdio` 已实现，`http` 是 roadmap"。红→绿是 **4 failed / 2 passed → 6 passed**（0.48 s），CLI crate **153 → 159**，工作区 **530 → 536**（58 → 59 个结果摘要，0 failed / 0 ignored）；6 处变异全部致死（W1 杀 4、W2 杀 2、W3–W6 各杀 1），矩阵前后 `main.rs` 仍是 `ea60d478…`。三项原生验收继续 BLOCKED，口径与节点 9/10 完全相同。

## 2. 旧提示到底差在哪（逐条对照）

| 现象（HEAD 实测） | 为什么不够 | 现在（同一棵树实测） |
| --- | --- | --- |
| `Error: "unsupported transport 'http'; use stdio"` | `Debug` 引号让它像内部故障，而不是"这个值不行" | `error: invalid value 'http' for '--transport <TRANSPORT>'` |
| `exit=1` | 与运行时失败同码；而 `--transport` 缺值这种同类用法错误已经是 2 | `exit=2`，与所有解析错误同码 |
| `--transport HTTP` / `sse` / `''` 也是同一句话 | 分不清"没实现"和"拼写不对" | 同一规则拒绝，但 `stdio `（尾随空格）额外得到 `tip: a similar value exists: 'stdio'` |
| `--help` 只写 `[default: stdio]`，全文不提 http | 猜之前学不到边界 | `--help` 同时给出 `[possible values: stdio]` 和 "`http` is roadmap" 这句说明 |
| `mcp --help` 的 `serve` 行说明为空 | 子命令看起来像未文档化的入口 | `serve  Serve MCP tools over newline-delimited JSON-RPC frames on stdin/stdout` |
| 规格写 `--transport <stdio|http>` | 规格广告了一个实现会拒绝的值 | R3 标题面补一句：`http` 是 roadmap，本构建在解析期拒绝任何非 `stdio` 值 |

## 3. 为什么把拒绝放进解析器，而不是只把句子写得更客气

只改文案能解决引号与"没实现"这两条，但会留下三处仍然错的东西：退出码仍是 1；`--help` 仍然学不到集合（除非再手写一遍，于是同一事实有两处真相）；而且实现里仍然保留一个 `if transport != "stdio" { Err(..) }` 分支——它在接受集合被解析器限死之后**永不可达**，属于"看起来安全其实不执行"的代码。

放进解析器后只有一个强制点：`value_parser` 同时决定 `--help` 的 `[possible values: …]`、错误消息里的 `[possible values: …]`、以及"值不行就不进入 `serve_mcp_stdio`"。分派处因此可以诚实地写成 `McpCommands::Serve { transport: _ }`，并留注释说明能到达这里的只可能是 `stdio`。退出码也自动归位：clap 把用法错误报成 2，与 `--transport` 缺值一致。

两个刻意没做的事：(1) 不引入 `Transport` 枚举 + `ValueEnum`。`PossibleValuesParser` 在只有一个合法值时给出的帮助与错误完全一致，而 `ValueEnum` 会把一个"roadmap 占位"提升成 crate 级类型；等 HTTP 真的实现时再引入类型才是正确的顺序（这条判断写进规格条款，避免下一个人误以为漏了）。(2) 不实现 HTTP、也不返回"部分实现"——那会把 E6 从 `blocked` 变成未经授权的实现声明。

## 4. 测试与被测面

`crates/aitools-cli/tests/cli_transport_refusal.rs` 的 6 个用例全部用 `env!("CARGO_BIN_EXE_aitools")` 起真二进制，不经过库函数：

1. `spec_009_r3d_http_transport_refusal_names_the_value_option_and_supported_set` — exit 2、stdout 为空、stderr 同时含 `'http'`、`--transport`、`stdio`、`possible values`，并断言 `Error: "` 这种 Debug 引号形态**不得回归**。
2. `spec_009_r3d_refusal_writes_no_frames_and_starts_no_session` — 先喂一帧合法的现代 `server/discover` 再要求 `http`；若拒绝发生在循环启动之后，stdout 会出现回答帧。这条把"零字节"从推论变成断言。
3. `spec_009_r3d_every_non_stdio_name_is_refused` — `HTTP` / `sse` / `streamable-http` / `stdio ` / `""` 五种全部 exit 2 且 stdout 空。
4. `spec_009_r3d_help_documents_the_only_supported_transport` — `mcp serve --help` 必须包含 `--transport`、`stdio`、`possible values`，并且**提到 http**（否则读者学不到它缺席）；`mcp --help` 的 `serve` 行不得是空描述。
5. `spec_009_r3d_stdio_still_serves_a_discover_frame` — 接受侧不回退：仍回答一帧 DiscoverResult，`supportedVersions` 与 `aitools_cli::SUPPORTED_PROTOCOL_VERSIONS` 逐项相等，stdin 关闭后 exit 0。
6. `spec_009_r3d_omitted_flag_defaults_to_stdio` — 省略 flag 仍然是 stdio，不能变成必填参数。

进程侧的一个方法点：**stdin 故意不关闭**。旧形态若"先起会话再拒绝"，子进程会挂住等输入；用例用 `try_wait()` 轮询 + 20 秒墙上时钟护栏，超时即 panic 并 kill，因此"拒绝得慢"和"拒绝得不对"是两种可区分的失败，而不是同一个绿。

## 5. 红 → 绿

红是在**未修改的 HEAD 二进制**上跑的：把 `git show HEAD:crates/aitools-cli/src/main.rs` 写回工作文件、跑一次目标、再还原并比对 sha256（`restore byte-identical: True`）。结果 `4 failed / 2 passed`，失败消息里原样留着旧表面：`left: Some(1)`、`stderr was "Error: \"unsupported transport 'http'; use stdio\"\n"`，以及 `--help` 实际打印的那一段（`--transport <TRANSPORT>  [default: stdio]`，全文无 http）。两个通过的是接受侧（用例 5、6），这是预期——本节点移动的是拒绝的位置，不是新增 stdio 行为；如果红是 6/6 全红，反而说明断言里掺了无关属性。

绿灯与实测表面：[2026-12-09-11-r3d-green.txt](evidence/2026-12-09-11-r3d-green.txt)（6/6 in 0.48 s + 11 种命令行形态的字面 stderr/stdout 字节数）。红：[2026-12-09-11-r3d-red.txt](evidence/2026-12-09-11-r3d-red.txt)。

## 6. 变异矩阵

对 `main.rs` 注入 6 处单点缺陷，严格串行、唯一锚点（锚点数 ≠ 1 即中止）、每步 `cmp` + sha256 校验还原，命令统一 `--no-fail-fast`：

| 变异 | 对应条款 | 致死 |
| --- | --- | --- |
| W1 删掉 `value_parser`（回到自由字符串） | 拒绝发生在解析期 | 4 |
| W2 接受集合扩成 `["stdio","http"]` | 只接受 `stdio`；不声称有 HTTP | 2 |
| W3 删掉 `default_value = "stdio"` | 省略 flag 仍是 stdio | 1 |
| W4 帮助文本不再提 http | 帮助写明缺席的传输 | 1 |
| W5 删掉 `Serve` 变体的文档注释 | `mcp --help` 描述该子命令 | 1 |
| W6 `hide_possible_values = true` | 猜之前就能读到集合 | 1 |

矩阵前后 `main.rs` sha256 均为 `ea60d478…`（`equal to before: True`）。W1 最关键：它精确复现节点 11 之前的实现，四个用例因此不是装饰。两处**被排除**的候选同样写进日志——改 `serve_mcp_stdio()` 本身（属节点 9/10 的已变异范围）、调整 `#[arg]` 属性顺序（无观察行为差异，断言它只会制造"重构即失败"的假测试）。日志：[2026-12-09-11-r3d-mutations.txt](evidence/2026-12-09-11-r3d-mutations.txt)。

## 7. 本节点纠正的两处流程错误（不是实现缺陷）

1. **门禁跑在了格式化之前。** 第一轮门禁报 `fmt_exit=1`，差异全部来自我新加的未跟踪测试文件（三处 `assert!`/`concat!` 换行形态）。`cargo fmt --all` 之后**所有 Rust 读数重跑**：fmt/clippy/doc/workspace test/CLI test 的绿是格式化后树上的读数，不是沿用第一次的。日志：[2026-12-09-11-r3d-validation.txt](evidence/2026-12-09-11-r3d-validation.txt) 顶部说明。
2. **沿用了节点 10 脚本里的假绿命令。** `pnpm --filter @aitools/renderer-svelte test` 的 `exit=0` 只代表"pnpm 找不到该脚本且零输出地返回"（`pnpm_test_output_bytes=0`，该包只有 `dev`/`build`/`check`）。本轮脚本故意把假命令与真命令并排跑，真命令 `node --test tests/*.test.ts`（在 `packages/renderer-svelte` 内）得 **tests 80 / pass 80 / fail 0**、exit 0。这是节点 10 已记录教训的复现，处置一致：每条门禁命令必须留下可核对读数（条数或字节数），只看 exit code 不够。

## 8. 已知边界与 BLOCKED 半区

- **HTTP / Streamable HTTP 仍未实现。** 本节点只改拒绝的位置与说法，`--transport http` 依旧是"不支持"。清单条目 E6 继续 `blocked`，解阻条件仍是"单独开实现票 + 新清单一节，不并入 stdio 清单"；本轮已把 E6 的解阻描述从"只有明确拒绝"更新为解析期事实（exit 2、stdout 零字节、帮助给出集合）。
- **清单条目集合未因本节点变化**：42 项 = 29 `automated` / 4 `source-only` / 9 `blocked` 不变。理由是拒绝发生在任何 JSON-RPC 帧之前、stdout 零字节，不构成一次协议交互，因此属于 CLI 用法合同（SPEC-009-R3d + 本节点 6 个用例），不塞进 §4 的协议项去改计数。
- **三项原生验收继续 BLOCKED**，条件与节点 9/10 逐字相同：**签名 WebKit**（本机枚举到的有效签名身份为 **0**，需能产生有效身份的开发机与授权的打包/公证）；**物理键盘 / IME**（需真实硬件输入会话与用户在场）；**唤醒 / RSS / 安装器预算**（需安装到 `/Applications` 并测量运行时；TCC **未测量**——既不是"通过"也不是"权限拒绝"，本轮也没有任何 TCC 动作）。
- 本轮门禁的 bench 读数（`P50=988 µs / P99=1,431 µs`，LMDB `0/1 µs`）只是同机记录，不构成唤醒/RSS/安装器验收，也没有放松任何预算。

## 9. 门禁数据与下一步

最终树：`fmt_exit=0`、严格 Clippy `exit=0`（6 行 warning 全是既有 manifest 噪声：未使用的 `enigo`/`xcap` 工作区依赖与 `workspace.package.version`）、严格 rustdoc `exit=0`（`doc_unresolved_or_error_lines=0`）、`cargo test --offline --workspace --no-fail-fast` **536 passed / 0 failed / 0 ignored**（59 摘要）、CLI `-p aitools-cli` **159 / 0**（其中 6 个 `spec_009_r3d_*`）、逐文件回放 **6/6**、逐目录审计 **11/11**、渲染 **80/80**、`svelte-check` **0 errors / 0 warnings**、build exit 0（806 ms）、SDK typecheck exit 0（0 字节输出）、bench exit 0、`git diff --check` 干净、`tag_count=2`（`v1.0.0`、`v1.0.0-rc.1`，未动）。

下一步（授权内）：任务 04 与 06 的最小可行设计已写进两张票（收据版本化合同、身份字段、保留与脱敏、幂等重试；分页/发现合同与收据及 schema 版本绑定），实现本身仍阻塞于真实宿主执行器与落盘授权，故继续保持 BLOCKED 并给出解阻条件；HTTP 传输需要新票据与新的验收小节。
