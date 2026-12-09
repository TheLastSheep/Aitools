# aitools

**AI-Native Desktop Launcher & Three-Tier Plugin Ecosystem Platform**  
**AI 原生桌面效率启动器与三层插件生态平台**

`aitools` is built strictly under **Spec-Driven Development (`SPEC-000`–`SPEC-014`)** with a Rust + Tauri v2 host core, Svelte 5 dual-mode launcher & diagnostic workbench (`DSH`), sandboxed WebAssembly (`wasmtime`) execution, legacy ZTools/uTools (`rquickjs`) compatibility, and bidirectional Model Context Protocol (`MCP`) orchestration.

---

## macOS Quick Start / macOS 本机试用

Apple Silicon 本地构建（ad-hoc 签名，不含公证或自动更新产物）：

```bash
APPLE_SIGNING_IDENTITY=- pnpm tauri build --ci --bundles app,dmg \
  --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

产物位于 `target/release/bundle/{macos,dmg}/`。启动后可用 `Alt+Space` 或菜单栏的 **Show Launcher**；快捷键被其他应用占用时，也可点击 Dock 图标或在 Finder 再次打开运行中的 app。将受信任、已解包的 ZTools 插件目录放在 `~/.aitools/plugins/ztools/` 下，重启后即可搜索。该流程不修改原插件文件，也不会迁移 ZTools 的数据库或全局设置。

---

## Architecture Overview / 系统架构全景

```mermaid
flowchart TB
    subgraph UI["Frontend & SDK (pnpm Monorepo)"]
        Svelte["packages/renderer-svelte<br/>(Svelte 5 Launcher + DSH Panel)"]
        SDK["packages/aitools-sdk<br/>(@aitools/sdk Typed IPC)"]
    end

    subgraph Host["Tauri v2 Desktop Host & CLI"]
        TauriApp["src-tauri (aitools-desktop)<br/>Global Hotkey + Main/Plugin Capabilities"]
        PluginBridge["tauri-plugin-aitools<br/>(aitools-plugin:// & aitools-sync://)"]
        CLI["crates/aitools-cli<br/>(plugin init/audit/pack/migrate, mcp serve, harness, doctor)"]
    end

    subgraph Runtime["Execution & AI Orchestration Layer"]
        AI["crates/aitools-ai<br/>(ContextEnvelope, Parallel DAG, 120s HITL, MCP Client)"]
        JS["crates/aitools-js-bridge<br/>(Frozen Triple-Global Shim + Lazy rquickjs)"]
        Wasm["crates/aitools-wasm-host<br/>(wasmtime 64 MiB / Fuel Sandbox + WIT 0.2.0)"]
    end

    subgraph Core["Foundation Layer (Strict Acyclic DAG)"]
        CoreCrate["crates/aitools-core<br/>(heed LMDB Atomic _rev + Pinyin Hybrid Search)"]
        Native["crates/aitools-native<br/>(PreFocusContext, Hotkey, OS Keychain)"]
        Telemetry["crates/aitools-telemetry<br/>(Monotonic seq JSONL, Scrubbing, Anomaly Profiler)"]
    end

    Svelte --> TauriApp
    SDK --> PluginBridge
    TauriApp --> PluginBridge
    PluginBridge --> AI & JS & Wasm & CoreCrate & Native & Telemetry
    CLI --> AI & CoreCrate & Telemetry
    AI & JS & Wasm --> CoreCrate & Telemetry
```

---

## Core Performance Metrics / 核心性能基线 (`SPEC-000`)

Measured locally on Apple Silicon (`cargo bench -p aitools-core --bench wake_latency` and `pnpm tauri build`):

| Metric | `SPEC-000` Target (P50 / CI Max) | Measured Baseline |
| :--- | :--- | :--- |
| Hybrid search (1,200 features) | `<= 5 ms` | **`P50 = 389 us`**, **`P99 = 1,460 us`** |
| LMDB document lookup (`get_doc`) | `<= 300 us` / `<= 5 ms` | **`P50 = 0 us`**, **`P99 = 1 us`** |
| macOS `.app` bundle footprint | `<= 14 MiB` target | **`9.25 MiB`** |
| macOS `.dmg` release installer | `<= 18 MiB` hard ceiling | **`4.84 MiB`** |

---

## Three-Tier Plugin Ecosystem / 三层插件生态体系 (`SPEC-008`, `SPEC-012`)

| Tier | Runtime | Manifest | Built-in Plugins (`plugins/builtin/`) | Examples (`examples/plugins/`) |
| :--- | :--- | :--- | :--- | :--- |
| **Tier 1 (`legacy-compat`)** | Child Webview (`aitools-plugin://`) + `aitools-sync://` + lazy `rquickjs` + frozen `window.aitools === window.ztools === window.utools` | `plugin.json` | `snipaste-legacy`, `todo-legacy` | `legacy-color-sample` |
| **Tier 2 (`native-ui`)** | Async Tauri v2 IPC via `@aitools/sdk` (`db.*`, `ai.*`, `telemetry_log`) + `SKILL.md` | `aitools.manifest.json` | `clipboard-history`, `translation`, `terminal-launchpad`, `dev-docs-reference` | `aitools-plugin-smart-clip` |
| **Tier 3 (`rust-wasm`)** | Zero-Webview `wasmtime` sandbox (64 MiB memory cap, fuel limits, `wit/aitools-plugin.wit`) | `aitools.manifest.json` + `.wasm` | `json-codec`, `timestamp-calc` | `aitools-plugin-devtools` |

---

## 5-Minute Plugin Quickstart / 5 分钟插件开发上手

### 1. Scaffold, Audit, and Sign-Pack a Plugin

```bash
# Scaffold a Tier 2 (native-ui) or Tier 3 (rust-wasm) plugin
cargo run -p aitools-cli -- plugin init my-tool --template native-ui --dir ./my-tool

# Validate manifest schema, SKILL.md, bundle size (< 10 MB), and permissions
cargo run -p aitools-cli -- plugin audit ./my-tool

# Create a reproducible signed .atp archive using your Ed25519 key
cargo run -p aitools-cli -- plugin pack ./my-tool --out my-tool.atp --sign ~/.aitools/release-key.pem
```

### 2. Migrate a Legacy v1 uTools/ZTools Plugin (`SPEC-012-R4`)

```bash
# Generates aitools.manifest.json, SKILL.md, and MIGRATION_REPORT.md (flags any .node addons)
cargo run -p aitools-cli -- plugin migrate ./legacy-plugin --out ./migrated-plugin
```

### 3. Minimal `@aitools/sdk` Example (Tier 2)

```ts
import aitools from '@aitools/sdk';

aitools.onContextEnter(async (ctx) => {
  await aitools.log.info('hydrated selection', { traceId: ctx.trace_id });
  await aitools.db.put({ _id: `clip:${Date.now()}`, text: ctx.selection?.raw_text ?? '' });
});
```

---

## Bidirectional MCP Integration / 双向 MCP 接入

### Expose `aitools` Tools to External Clients (Claude Code, Codex, Cursor)

```bash
cargo run -p aitools-cli -- mcp serve --transport stdio
```

Example MCP client configuration:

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

The `aitools mcp serve --transport stdio` slice serves both protocol generations: the 2026-07-28 shape (`server/discover`, per-request `params._meta`, `ping`, no handshake) and the 2025-11-25 shape (`initialize` negotiation), over newline-delimited frames with four distinct byte budgets and recovery after malformed or oversized input. `tools/list` and `tools/call` cover three real offline tools: `text.json_format`, `text.base64_encode`, and `text.base64_decode`. Calls pass through `PolicyGuard`; caller-supplied approval is not authorization, and unavailable executors never report success. The client-facing contract, the verification status of every item, and the reproduction commands live in [the external-Agent acceptance checklist](docs/verification/mcp-external-agent-acceptance.md); items marked `source-only` or `blocked` there are **not** verified. Desktop approval, installed-plugin execution, `resources/read`, Streamable HTTP transport and third-party client sessions (Claude Code / Codex / Gemini CLI / Cursor) remain pending. `--transport` accepts **only** `stdio`: any other value is rejected while arguments are parsed (exit 2, zero bytes on stdout, `[possible values: stdio]` in both the error and `mcp serve --help`), so a wrong transport name is a usage error rather than a session that starts and then has nothing to say. See [SPEC-009-R3a–R3d](docs/specs/SPEC-009-cli-mcp-skills-and-dsh.md).

### Consume External MCP Servers (`mcp_servers.json`)

`aitools-ai` (`mcp_client.rs`) currently parses `mcpServers` configuration and models external tools as `Tier2DestructiveOrExternal`. A live external connection lifecycle, discovery and the proposed `10,000 ms` timeout have not been implemented or verified; adding `<app_data_dir>/mcp_servers.json` alone does not establish a working connection. See [SPEC-013 status](docs/specs/SPEC-013-bidirectional-mcp-skills-and-dsh.md).

---

## Shortcuts & Diagnostic Controls / 快捷键与调试工作台

| Shortcut | Mode / Window | Action |
| :--- | :--- | :--- |
| Global Hotkey (configurable) | `main` launcher | Captures `PreFocusContext` (`SPEC-001`), opens launcher with context chips & zero-query AI actions |
| `Tab` or `@` prefix | `main` search input | Switches seamlessly between `< 5 ms` hybrid launcher search and AI Agent DAG orchestration |
| `Cmd+Shift+D` | `dsh` window | Toggles the **Developer & Diagnostic Harness (DSH)** panel (live log stream, fault injector, bundle export) |
| Inline HITL Prompt | Agent session | Approves or rejects suspended `Tier1StateMutating` / `Tier2DestructiveOrExternal` DAG tool steps (`120 s` timeout) |

---

## Documentation / 文档

[文档索引](docs/README.md) · [节点进度与验证记录](docs/progress/README.md) · [Agent 执行底座路线](docs/design/agent-native-execution-roadmap.md)

最新源码节点：[SPEC-009-R8 验收清单 §7 的可执行门禁，并验证门禁自身](docs/progress/2026-12-09-13-gate-script.md)（基线 `407118a`：任务 05 验收面，**16 步全绿**、`--selftest` **19 场景全对 / 宽松模型 12 处判错**、**17 处变异全致死**；`bash scripts/aitools-gate.sh` 取代 §7 的手工命令链；门禁第一次跑就在自己身上抓到"循环只断言最后一条命令退出码"这类假绿；顺带纠正节点 12 声称却未落地的 `Version: 1.5.0`）；上一节点为 [SPEC-009-R3e `tools/list` 分页、按 `tool_id` 确定排序、游标随目录指纹失效](docs/progress/2026-12-09-12-r3e-pagination.md)（基线 `dc44cba`：任务 06 的 **06a** 切片，红 **4/5** → **10/10** 用例、CLI **159 → 169**、工作区 **546/0/0**、10 处单点变异全部致死、真实帧 **959 → 1071 字节**；验收清单 **46 项 = 32 automated / 5 source-only / 9 blocked**，其中多页遍历 B15 是 `source-only`、`list_changed` 未实现）；再上一节点为 [SPEC-009-R3d 传输选择在解析期失败并说清支持集合](docs/progress/2026-12-09-11-r3d-transport-refusal.md)（基线 `6589692`：任务 05 的传输提示复核，4 项真红→**6/6**、CLI **153 → 159**、工作区 **536/0/0**、6 处单点变异全部致死；`mcp.rs` 未改动一个字节，**未实现 HTTP**）；更早为 [SPEC-009-R3c 外部 Agent 验收清单落地](docs/progress/2026-12-09-10-r3c-acceptance.md)（基线 `f941d59`：验收清单 **29 automated / 4 source-only / 9 blocked**、CLI **148 → 153**、工作区 **530/0/0**、10 处单点变异全部致死）与 [SPEC-009-R3b 有界 stdio 帧与显式协议版本合同](docs/progress/2026-12-09-09-r3b-stdio-framing.md)（基线 `e23647d`：CLI **130 → 148**、工作区 **525/0/0**）与 [SPEC-017-R3j 审批到期边界收口](docs/progress/2026-12-09-08-r3j-deadline.md)（`e47e7ad`：Rust **507/0/0** 未变、renderer **77 → 80**）与[提交态全套验证复跑](docs/progress/2026-12-08-07-final-validation.md)（`50f6ef3`：6 回放 / 11 审计）。客户端接入顺序与逐项验证状态见[外部 Agent MCP 接入验收清单](docs/verification/mcp-external-agent-acceptance.md)。源码侧任务 01–03、05 已 source-verified，任务 06 的 06a（发现与分页合同）已交付；任务 04 与 06b（收据落盘、描述变化使旧授权失效）、第三方 MCP 客户端实际联调，以及签名 WebKit、物理键盘/IME、wake/RSS 三项原生验收仍为 BLOCKED。

## Verification & Development Commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace
cargo bench -p aitools-core --bench wake_latency
pnpm --filter @aitools/renderer-svelte check && pnpm --filter @aitools/renderer-svelte build
./packages/renderer-svelte/node_modules/.bin/tsc -p packages/aitools-sdk/tsconfig.json --noEmit
```
