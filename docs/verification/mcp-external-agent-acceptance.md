# 外部 Agent MCP 接入验收清单（stdio）

本文件是 `aitools mcp serve --transport stdio` 面向外部 Agent 的**验收记录**。它回答四个问题：一个外部客户端要按什么顺序说话才能接得上；每一条合同行为目前是被真实进程跑绿了（`automated`）、只在源码与单元测试里成立（`source-only`），还是根本没被验证（`blocked`）；`server/discover` 在这套顺序里扮演什么角色；以及要把剩下的 `blocked` 半区变成事实，具体缺什么。

**当前状态：源码侧 `automated` 通过（`spec_009_r3c_*` 5 个用例全绿，10 处单点变异全部致死）；第三方客户端联调整半区为 `blocked`。** 本文件不包含任何"已用 Claude Code / Codex / Gemini CLI / Cursor 验证过"的结论，这类结论只能来自 §6 的解阻流程。

## 1. 依据与边界

- 规格条款：[SPEC-009-R3b 与 R3c](../specs/SPEC-009-cli-mcp-skills-and-dsh.md)。R3b 定义帧与版本合同，R3c 规定"验收必须可执行、且被阻塞的那一半必须点名"。
- 实现：`crates/aitools-cli/src/mcp.rs`，sha256 `26d0480edb4af96b1103eacd74ad94ddd7f3f9c0b21466079a021717a23a5db2`（节点 9 末态，本节点未改动）。
- 可执行清单：`crates/aitools-cli/tests/mcp_client_conformance.rs`（5 个用例）与 `crates/aitools-cli/tests/mcp_protocol.rs`（15 个用例）；两者都启动真实的 `aitools mcp serve --transport stdio` 子进程并读写真实 stdin/stdout。
- 原始证据：[逐帧往返实录与预算实测](../progress/evidence/2026-12-09-10-r3c-transcripts.txt) · [变异矩阵](../progress/evidence/2026-12-09-10-r3c-mutations.txt) · [绿灯运行](../progress/evidence/2026-12-09-10-r3c-green.txt) · 节点报告 [2026-12-09-10-r3c-acceptance.md](../progress/2026-12-09-10-r3c-acceptance.md)。
- 状态口径（**文档里的说法不算验证状态**）：
  - `automated` — 真实子进程 + 真实帧往返，脚本可复跑，本清单给出字面请求与字面结果。
  - `source-only` — 合同在源码与单元测试里成立，但从当前工具目录出发的合法客户端请求无法到达该分支；不得写成"已对客户端验证"。
  - `blocked` — 需要本轮授权之外的动作（第三方客户端安装与配置、真机验收），解阻条件写在 §6。
- 本轮明确**没有做**的事：没有安装或配置任何第三方 MCP 客户端，没有写入任何真实用户 profile 或 `~/.claude.json` / `mcp.json` 之类配置文件，没有联网，没有实现 HTTP/Streamable HTTP，没有新增第四个工具，没有触碰桌面审批通道。

## 2. 结论摘要

| 分组 | automated | source-only | blocked |
| :--- | :--- | :--- | :--- |
| A 发现与版本协商（§4.1） | 7 | 0 | 1 |
| B 目录与工具调用（§4.2） | 8 | 1 | 2 |
| C 帧完整性与会话恢复（§4.3） | 10 | 1 | 0 |
| D 预算与失败语义（§4.4） | 4 | 2 | 0 |
| E 外部真实客户端与原生验收（§6） | 0 | 0 | 6 |
| **合计** | **29** | **4** | **9** |

条目口径：一个编号算一项。§4.2 的 B2/B3/B4 是三个契约项、共用一张表格行；§4.3 的 C8b 是 C8 的子例、不单列。因此 42 项 = 8 + 11 + 11 + 6 + 6。

合计不含 §6 末尾另列的三项原生验收（签名 WebKit、物理键盘/IME、唤醒/RSS/安装器），它们不属于 MCP 接入合同，但保持 `blocked` 的口径与本清单一致。

## 3. 外部客户端接入顺序

启动命令与客户端配置（以标准 MCP stdio 配置形状为例）：

```bash
aitools mcp serve --transport stdio
```

```json
{
  "mcpServers": {
    "aitools": {
      "command": "aitools",
      "args": ["mcp", "serve", "--transport", "stdio"]
    }
  }
}
```

推荐顺序，以及每一步为什么这样走：

1. **第一帧发带 `params._meta` 的 `server/discover`。** `_meta` 里写你自己实现的最新版本加空的 `clientCapabilities`。两种结果都给出确定性答案：命中支持版本就返回 `DiscoverResult`（`supportedVersions` / `capabilities` / `ttlMs` / `cacheScope`），版本不被支持就返回 `-32022` 且 `data.supported` 列出全部可用版本，客户端据此重选。**裸的 `server/discover`（不带 `_meta`）是旧代际请求，只会得到 `-32601 / unknown_method`**（见 A6），所以探测帧必须自带元数据。
2. **此后每条请求在 `params._meta` 里同时带 `io.modelcontextprotocol/protocolVersion` 和 `io.modelcontextprotocol/clientCapabilities`。** 少任一键都会掉进 2025-11-25 的旧路径（服务端只在 `_meta` 里出现这两个键之一时判定为现代请求），键名写错或类型不对会得到 `-32602` 并在 `data.reason` 里指明是哪个键。
3. **不要对现代路径发 `initialize`。** 2026-07-28 已移除握手，服务端回 `-32601 / handshake_removed` 并在 message 里指向 `server/discover`。只有 2025-11-25 形状的客户端才发 `initialize`，且必须齐备 `protocolVersion`、`capabilities`、`clientInfo`。
4. **通知发完就等下一条，不要等回包。** `notifications/*` 按合同必须静默，等待回包的客户端会自己造成超时。
5. **一请求一回答，按行读。** 每条响应都是单行 JSON 并在写出后立即交给操作系统；客户端不应期待批处理，服务端也不接受批量数组帧。
6. **请求 `id` 用整数或字符串。** 对象或数组 `id` 会被拒绝且不回显该 `id`（`id: null`），因为它无法被安全地回送。

## 4. 逐项清单

以下每条给出字面请求帧、字面期望结果、状态与证据。除注明外，请求与结果都直接取自 §1 链接的实录文件。

### 4.1 发现与版本协商

**A1 · `server/discover` 公布版本与身份** — `automated`

```json
{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}
{"id":1,"jsonrpc":"2.0","result":{"_meta":{"io.modelcontextprotocol/serverInfo":{"name":"aitools","version":"1.0.0"}},"cacheScope":"public","capabilities":{"tools":{}},"resultType":"complete","supportedVersions":["2026-07-28","2025-11-25"],"ttlMs":3600000}}
```

判定要点：`resultType` 必须是 `complete`；`supportedVersions` 按新→旧排序；`ttlMs` 落在 `1_000..=86_400_000`；`cacheScope` 必须是 `public`（无状态适配器的结果与客户端身份无关，标成 `private` 会误导客户端去做无谓的按会话缓存）。
证据：`spec_009_r3c_modern_client_lockstep_session`、`spec_009_r3b_server_discover_advertises_versions_and_identity`；变异 V2（`cacheScope` 改 `private`）、V3（`ttlMs` 改 0）各致死 2 项。

**A2 · 不支持的版本给出可恢复的错误** — `automated`

```json
{"jsonrpc":"2.0","id":9,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01","io.modelcontextprotocol/clientCapabilities":{}}}}
{"error":{"code":-32022,"data":{"requested":"2099-01-01","supported":["2026-07-28","2025-11-25"]},"message":"Unsupported protocol version"},"id":9,"jsonrpc":"2.0"}
```

服务端保留码 `-32002`、`-32042` 一律不出现（由 `spec_009_r3b_protocol_errors_never_adopt_a_reserved_legacy_code` 钉住；变异 V8 同时致死该单元测试）。
证据：`spec_009_r3c_version_probe_recovery_sequence`。

**A3 · 缺 `clientCapabilities` 的请求给出键名** — `automated`

请求 `_meta` 只带 `io.modelcontextprotocol/protocolVersion` → `-32602`，`data.reason == "io.modelcontextprotocol/clientCapabilities"`。证据：`spec_009_r3c_version_probe_recovery_sequence`。

**A4 · 无关 `_meta` 不触发版本判定** — `automated`

`params._meta` 只有 `progressToken` 的请求必须继续走 2025-11-25 路径，不能凭空产生版本错误。证据：`spec_009_r3b_modern_request_requires_per_meta_fields`（内含 progressToken-only 对照组）、`spec_009_r3c_version_probe_recovery_sequence`。节点 9 的变异 M3（把 era 判定改成"两键必须同时具备才算现代请求"）对应的正是这条分支。

**A5 · 现代路径拒绝 `initialize` 并指向 discover** — `automated`

```json
{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}
{"error":{"code":-32601,"data":{"reason":"handshake_removed"},"message":"initialize was removed in 2026-07-28; call server/discover and send the version in params._meta"},"id":3,"jsonrpc":"2.0"}
```

证据：`spec_009_r3c_modern_client_lockstep_session`、`spec_009_r3b_initialize_is_rejected_in_the_modern_era`。

**A6 · 旧路径不服务 `server/discover`** — `automated`

不带 `_meta` 的 `server/discover` → `-32601 / unknown_method`，message 为 `Method not found: server/discover`。这是刻意的 era 隔离：发现端点属于现代合同。因此**探测帧必须自带 `_meta`**（§3 第 1 步），把裸 `discover` 当成"看看服务器支持什么"的写法会让客户端只拿到一个看不出原因的错误。
证据：`spec_009_r3c_version_probe_recovery_sequence`、`spec_009_r3c_legacy_client_handshake_session`；实录 A 段第一条与 E 段第一条正好是这两种写法的前后对照。

**A7 · 旧握手只承诺握手代际的版本** — `automated`

2025-11-25 形状的 `initialize` 即使请求 `2026-07-28`，也只回 `"protocolVersion":"2025-11-25"`，且 `serverInfo` 在 result 顶层而不是 `_meta` 里。
证据：`spec_009_r3c_legacy_client_handshake_session`、`spec_009_r3b_legacy_initialize_negotiates_the_handshake_version`；变异 V7（旧握手回显现代版本）致死 5 项。

**A8 · 外部客户端是否按 `ttlMs` / `cacheScope` 复用发现结果** — `blocked`

服务端把这两个字段写对了是可证明的（A1），但"客户端读到 `ttlMs: 3600000` 之后是否真的减少重复探测"只有接入真实客户端才 measurable。解阻条件见 §6。

### 4.2 目录与工具调用

**B1 · `tools/list` 只公布三个真实 executor，按名排序** — `automated`

现代结果（截断展示，完整帧 959 字节）：

```json
{"jsonrpc":"2.0","id":4,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}
{"id":4,"jsonrpc":"2.0","result":{"_meta":{"io.modelcontextprotocol/serverInfo":{...}},"tools":[{"name":"text.base64_decode",...},{"name":"text.base64_encode",...},{"name":"text.json_format",...}]}}
```

目录顺序固定为 `text.base64_decode` → `text.base64_encode` → `text.json_format`，每项 `inputSchema` 为 `{type:object, required:[input], additionalProperties:false, properties.input:{type:string,maxLength:65536}}`。证据：`spec_009_r3c_modern_client_lockstep_session`（同时断言顺序与 schema 字面量）。

**B2/B3/B4 · 三个工具的真实计算结果** — `automated`

| 请求（`tools/call`，现代 `_meta`） | 字面结果核心 |
| :--- | :--- |
| `text.base64_encode` / `{"input":"你好"}` | `structuredContent.output == "5L2g5aW9"`，`isError == false`，`content[0].text` 为同一 JSON 文本 |
| `text.base64_decode` / `{"input":"5L2g5aW9"}` | `output == "你好"` |
| `text.json_format` / 紧凑 JSON | `output` 为两空格缩进的规范化文本 |

证据：`spec_009_r3c_modern_client_lockstep_session`（encode、json_format）、`spec_009_r3c_legacy_client_handshake_session`（decode）、`spec_009_r3a_stdio_executes_real_offline_tools`（R3a 不回退）。

**B5 · 调用方自报 `approved` 不构成授权** — `automated`

`arguments` 里带 `"approved": true` 属于 schema 之外的字段，直接 `-32602`/`invalid_arguments` 失败，而不是被当作许可。证据：`spec_009_r3c_budget_and_failure_semantics`、`spec_009_r3a_validates_arguments_and_limits`。

**B6 · `ping` 两代都回空结果** — `automated`

现代 `ping` 只比旧 `ping` 多一个 `_meta.io.modelcontextprotocol/serverInfo`；裸 `ping`（无 `params`）走旧信封，形如 `{"id":11,"jsonrpc":"2.0","result":{}}`。证据：`spec_009_r3b_ping_returns_an_empty_result_on_both_eras`；变异 V4（现代结果停止携带 serverInfo）致死 5 项、V5（把 serverInfo 挪到旧信封）致死 12 项。

**B7 · 通知必须静默** — `automated`

`notifications/cancelled`、`notifications/initialized` 之后 750 ms 内无任何输出字节，且后续请求照常回答。证据：`spec_009_r3c_modern_client_lockstep_session`、`spec_009_r3c_legacy_client_handshake_session`、`spec_009_r3b_notifications_never_receive_a_response`；变异 V6（通知按请求回包）致死 6 项。

**B8 · 两个客户端并发不共享状态** — `automated`

现代会话与旧会话交错读写：目录一致、信封按代际区分、同样输入得到同样输出、`id` 只回到发起方。证据：`spec_009_r3c_two_clients_do_not_share_state`。

**B9 · 无 executor 的已列工具回 `unsupported_capability`** — `source-only`

该分支存在且由 `mcp_execution.rs` 覆盖，但当前 `tools/list` 公布的三个工具都有真实 executor，因此**真实客户端拿不到这个结果**：调用未列出的工具会先命中 `-32602 Unknown tool name`（见 D2）。把它写成"已对客户端验证"是错的。

**B10 · 已安装插件、桌面上下文读取器、OS 动作可作为 MCP 工具调用** — `blocked`

需要真实宿主执行器接入 `tools/list` 与执行通道，属任务 04（审批收据/撤销语义）范围；解阻条件见 §6。

**B11 · `resources/read` / prompts** — `blocked`

未实现且未在 `capabilities` 中声明（`DiscoverResult.capabilities` 只有 `tools`），客户端不应调用；实现前无法给出验收项。

### 4.3 帧完整性与会话恢复

**C1 · 畸形 JSON 回一帧后继续** — `automated`

```json
{oops
{"error":{"code":-32700,"data":{"reason":"invalid_json"},"message":"key must be a string at line 1 column 2"},"id":null,"jsonrpc":"2.0"}
```

证据：`spec_009_r3b_malformed_json_gets_a_parse_error_and_the_session_continues`、`spec_009_r3c_*` 全部用例的"坏帧之后仍能对话"结构。

**C2 · 超过 1 MiB 的帧被丢弃且不吞掉下一条** — `automated`

```json
// 1,100,060 字节的一行
{"error":{"code":-32700,"data":{"discardedBytes":1100001,"limitBytes":1048576,"reason":"frame_too_large"},"message":"The message exceeds the frame budget and was discarded"},"id":null,"jsonrpc":"2.0"}
// 紧接的合法 ping 照常得到 {"id":5,"jsonrpc":"2.0","result":{}}
```

证据：`spec_009_r3b_oversized_frame_is_dropped_and_the_next_request_still_works`、`spec_009_r3b_real_subprocess_survives_oversized_and_malformed_input`、`spec_009_r3c_budget_and_failure_semantics`；节点 9 变异 M1 证明跨上限块含换行时的边界判定成立。

**C3 · 末帧无换行 → 报告一次并结束** — `automated`：`spec_009_r3b_truncated_final_frame_reports_once_then_stops`。

**C4 · 批量数组被拒绝而不是被拆开服务** — `automated`

```json
[{"jsonrpc":"2.0","id":1,"method":"ping"}]
{"error":{"code":-32600,"data":{"reason":"message_must_be_an_object"},"message":"an MCP frame must be one JSON-RPC request object; batch arrays are not supported"},"id":null,"jsonrpc":"2.0"}
```

证据：`spec_009_r3b_envelope_violations_return_invalid_request`；节点 9 变异 M8（批量数组改为静默丢弃）致死该项。

**C5 · 缺 `jsonrpc` 或非 `"2.0"`** — `automated` — `-32600 / jsonrpc_must_be_2_0`，可用的 `id` 会被回显（实测 `{"error":{...},"id":2,...}`）。证据：同 C4。

**C6 · 不可用的 `id` 不回显** — `automated` — 对象 `id` → `-32600 / id_must_be_a_string_or_integer` 且 `id: null`；字符串 `id`（如 `"req-a"`）是合法 JSON-RPC 2.0，正常服务并原样回送。证据：同 C4，实测见实录 C 段。

**C7 · `params` 非对象** — `automated` — `-32600 / params_must_be_an_object`。证据：同 C4。

**C8b · 同一帧内重复的 `method` / `params` 键只服务一次** — `automated` — `spec_009_r3b_duplicate_fields_yield_exactly_one_response`（serde 取后者，但响应恰好一帧，不会双写）。

**C8 · 一请求一回答：响应帧带换行且立即可读** — `automated`

这条是外部客户端最敏感的一条：节点 9 的集成用例批量写入后一次性读回，即使写入端不分帧也能通过。真实客户端写一条就等一条，缺分隔符 = 死锁。变异 V1（`writeln!` → `write!`）使 5 个 R3c 用例**全部在 10 秒应答超时上失败**（见变异日志 `finished in 10.02s`），同时致死 9 个 R3a/R3b 用例。注意：删掉 `writer.flush()?` 不会改变行为——`std::io::stdout()` 本身是 `LineWriter`，所以分帧的可观察载体是换行符，这一事实记录在此以免后续节点把 flush 当成被测属性。

**C9 · `stdout` 只出现完整协议帧** — `automated` — `spec_009_r3b_stdout_holds_only_complete_protocol_frames`；R3c 每个会话结束时额外断言 stderr 不含 JSON-RPC 帧、且退出后不再有多余帧。

**C10 · stdin EOF → exit 0** — `automated` — 三个 R3c 会话（含 2 次通知静默、7 类坏帧）均以 exit 0、stderr 0 字节、无迟到帧结束。

**C11 · `stdout` 写不出去时必须显式失败而不是假装恢复** — `source-only`

由模块内守卫 `spec_009_r3b_an_unwritable_stdout_ends_the_session_with_an_error`（`FailingSink`，只允许前 37 字节成功）钉住。集成层不可达：本会话的沙箱拒绝把 `stdout` 重定向到 `/dev/full`，因此没有真实进程级证据，这一项不得记为 `automated`。

### 4.4 预算与失败语义

**D1 · 工具输入预算按 UTF-8 字节计，边界含 65,536** — `automated`

65,536 字节的 `input` 正常执行；65,537 字节 → `isError: true`、`errorCode: input_too_large`，且**没有** JSON-RPC error code（这是工具结果，不是协议错误）：

```json
{"id":7,"jsonrpc":"2.0","result":{"_meta":{...},"content":[{"text":"{\"errorCode\":\"input_too_large\",\"message\":\"Input exceeds 64 KiB of UTF-8 text\",\"recoverable\":true,...}"}],"isError":true,...}}
```

证据：`spec_009_r3c_budget_and_failure_semantics`；变异 V10（关掉输入检查）致死 2 项。

**D2 · 调用未列出的工具是协议错误** — `automated` — `-32602 Unknown tool name`（MCP 规定 `tools/call` 指向不存在的工具时用 `-32602`）。此项曾经是本清单的错误预期（见 §5），变异 V9（改成 `-32601`）致死 2 项。

**D3 · 三条预算互不等价** — `automated` — 常量断言 + 实测：输入 64 KiB（`MAX_INPUT_BYTES`）、结果文本 256 KiB（`MAX_OUTPUT_BYTES`）、序列化帧 1 MiB（`MAX_FRAME_BYTES`）、单帧读取分配同为 1 MiB。

**D4 · 结果文本超过 256 KiB 时截断** — `source-only`

实测合法请求的最大值只有 **163,837 字节 = 0.625 预算**（65,535 字节的 `[1,1,…]` 经 `json_format` 放大），因此集成层到不了这条守卫；由节点 9 的模块内单元测试守住。

**D5 · 响应帧超过 1 MiB 时换成 `-32603 / response_frame_too_large`** — `source-only`

实测最大整帧 **426,202 字节 = 0.406 预算**；D4 同理，任何截断半帧的输出都被禁止。

**D6 · 通知/坏帧之后会话仍可用** — `automated`（同 C1/C2，列出是因为这是外部客户端排障时最先怀疑的点）。

## 5. 本清单纠正的说法

写清单与复核清单的过程本身发现了六处不能继续留在文档里的说法，处置如下（都是先按事实改判，不是为了让断言成立而放宽）：

1. **未列出工具不是 `isError/unsupported_capability`，而是 `-32602`。** 最初按 R3a 的语义把 `file.write` 预期成工具级失败；真实子进程回的是 `-32602 Unknown tool name`。复核 MCP 错误码表后确认实现正确、测试假设错：工具执行失败才是 result，指向不存在工具的调用是协议错误。已改测试预期并在 B9/D2 里把两个分支分清楚。
2. **裸 `ping` 不属于现代信封。** 曾预期无 `params` 的 `ping` 也带 `_meta.serverInfo`；实测是 `{"id":900,"jsonrpc":"2.0","result":{}}`。era 判定只看 `_meta`，这是 A4 的既有合同，清单按事实记录。
3. **README 里"full protocol conformance remain pending"过宽。** stdio 的帧/版本/发现合同已有可执行验收（本文件），仍 pending 的是 HTTP 传输、真实客户端联调、桌面审批与插件执行。README 与文档索引已按此改写。

4. **"先裸发一帧 `server/discover` 探测版本"是本清单初稿自己的错。** 照这条写接入代码的客户端会拿到 `-32601 unknown_method`，而不是版本列表——因为 era 判定只看 `params._meta`（A4），裸帧属于旧代际。实录文件里保留了这条错误写法的前后对照（A 段第一条 vs E 段第一条），§3 第 1 步与 A1 已改成带 `_meta` 的探测帧。教训与 R3c 条款一致：清单里给客户端的指令本身也要是可复跑的字面帧，否则它会变成一条"看起来对"的新传说。

5. **§2 表格的 B、C 两行原本用了两种计数口径。** B 行把 `B2/B3/B4` 合并计为 1 项、C 行把 `C8b` 单列为 1 项，同一张表里口径不一致（合计行 29/4/9 恰好是对的）。现已统一为"一个编号算一项"（B=8、C=10），并用脚本逐条抽取编号与状态标签复核四组后与表格比对；条目本身的状态标签没有任何变化。

6. **`--transport http` 的旧拒绝方式不足以让接入者看懂（节点 11 复核结论）。** 在此之前 CLI 答的是 `Error: "unsupported transport 'http'; use stdio"`、退出码 1：引号形态像内部故障，`use stdio` 分不清"还没实现"和"你拼错了"，`--help` 里也没有任何可接受集合的提示，而 [SPEC-009-R3](../specs/SPEC-009-cli-mcp-skills-and-dsh.md) 的标题面仍写作 `--transport <stdio|http>`。现已改为解析期拒绝（SPEC-009-R3d），并由 `crates/aitools-cli/tests/cli_transport_refusal.rs` 的 6 个真实子进程用例钉住。**本清单的条目集合没有因此变化**：拒绝发生在任何 JSON-RPC 帧之前，stdout 零字节，不构成一次协议交互，所以它属于 CLI 用法合同而非 §4 的协议项，只更新 E6 的解阻描述与这里的说法记录。

另外记录一次取证失误：第一轮"超长帧"实录用了 1,000,060 字节，而 1 MiB 是 1,048,576 字节，该帧其实合法、服务端正常回答 `ping`；换成真正超限的帧才拿到 `frame_too_large`。这类"标签写错但数字没错"的情况在实录文件里保留说明，不重写成看起来一次就对。

## 6. `blocked` 半区与解阻条件

每一项都要**具体的外部授权**，本轮授权（源码、测试、文档、向 `codex/compat-gaps` 普通提交推送）不足以执行其中任何一项。

| 编号 | 阻塞项 | 解阻条件（谁做什么） | 到位后如何记录 |
| :--- | :--- | :--- | :--- |
| E1 | Claude Code 实际连接 `aitools mcp serve` | 用户允许安装/使用该 CLI，并允许写入其 MCP 服务器配置（或提供一次等价的、由用户操作的会话） | 在 §4 对应项旁新增"客户端实录"块：版本号、命令、发现帧往返、目录读数、退出码；截图或日志存 `docs/progress/evidence/` |
| E2 | Codex CLI 实际连接 | 同上，且需确认其 MCP 配置路径与鉴权方式由用户授权 | 同上 |
| E3 | Gemini CLI 实际连接 | 同上 | 同上 |
| E4 | Cursor 实际连接 | 同上（GUI 应用，需要用户在场操作） | 同上 |
| E5 | 客户端是否按 `ttlMs` / `cacheScope` 缓存发现结果（A8） | E1–E4 任一完成，并观察两次相邻调用之间是否重复发 `server/discover` | 记录重复探测次数与时间间隔，而不是只记"已连接" |
| E6 | HTTP / Streamable HTTP 传输 | 单独成票。节点 11 只把**拒绝**移到了参数解析期（SPEC-009-R3d）：`--transport http` 现在 exit 2、stdout 零字节、`--help` 里给出 `[possible values: stdio]` 与"`http` is roadmap"；传输本身仍未实现，需要新的实现票 | 新清单文件，不并入本 stdio 清单 |

三项原生验收继续保持 `blocked`，与本清单无关但一并列出，口径与节点 9 相同：

1. **签名 WebKit 验收** — 需要能产生有效签名身份的开发机（本机枚举到的有效身份为 **0**）以及授权的 notarization/打包步骤。在此之前不得声称"已原生验证"。
2. **物理键盘 / IME 验收** — 需要真实硬件输入会话与用户在场操作；自动化夹具只能证明协议与状态机。
3. **唤醒 / RSS / 安装器预算验收** — 需要安装到 `/Applications` 并测量运行时；该动作与 TCC 授权均超出本轮授权范围。**TCC 仍是未测量**，既不是"通过"也不是"拒绝"。

## 7. 复跑方式

```bash
# 全部 5 个外部客户端形态用例（真实子进程，锁步）
cargo test --offline -p aitools-cli --test mcp_client_conformance

# 连同节点 9 的协议合同与执行用例一起，检查是否有回退
cargo test --offline --no-fail-fast -p aitools-cli \
  --lib --test mcp_client_conformance --test mcp_protocol --test mcp_execution
```

期望读数：conformance `5 passed / 0 failed`；lib `32`、mcp_protocol `15`、mcp_execution `5`；CLI crate 合计 **153**（节点 9 为 148）。变异矩阵的复跑方式与逐条注入点见 [变异日志](../progress/evidence/2026-12-09-10-r3c-mutations.txt) 表头；`--no-fail-fast` 是必需的，否则 cargo 在第一个失败目标就停止、致死数会被低估。

手工冒烟（不依赖测试夹具）：

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"ping","params":{}}' \
  | ./target/debug/aitools mcp serve --transport stdio
```

预期恰好 2 行输出：先 `DiscoverResult`（`resultType:"complete"`、`cacheScope:"public"`、`supportedVersions:["2026-07-28","2025-11-25"]`、`ttlMs:3600000`），再 `{"id":2,"jsonrpc":"2.0","result":{}}`，exit 0，stderr 空。实跑读数见 [实录 E 段](../progress/evidence/2026-12-09-10-r3c-transcripts.txt)。

## 8. 已知偏离

- **无状态适配层**：不保存会话，因此无法拒绝"握手之前的旧版请求"。现代客户端要确定性答案就探 `server/discover`（A1/A5/A6 就是这条偏离的补偿机制）。这一点写在规格里，不藏起来。
- **目录只有三个工具**：本清单的范围是"已公布能力必须真工作 + 未公布能力必须明确失败"，不是"覆盖 MCP 全部方法"。
- **预算是每帧与每调用级别的**：进程级总分配预算未实现（需要宿主侧计量），因此本清单不包含"整会话内存上界"这一项，也不暗示它已通过。
