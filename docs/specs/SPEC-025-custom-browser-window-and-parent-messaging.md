# SPEC-025 — 自定义浏览器窗口与父窗口消息能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6e`、`SPEC-016-R4a`、`SPEC-016-R4b`、`INV-SEC-01`；缺口分类 [`§4.1`](../verification/utools-api-gap-classification.md#41-窗口模型3-个1-个-b1-个-c1-个已实现)
- **范围（2 个）：** `createBrowserWindow`、`sendToParent`

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 |
| --- | --- | --- |
| `createBrowserWindow(url, options?, callback?)` | 创建插件自定义窗口，返回 uTools 托管的 Electron `BrowserWindow` 形状对象 | 每插件多窗口模型、独立窗口 label、父子关系、Electron `BrowserWindow` 兼容层、窗口生命周期与权限隔离 |
| `sendToParent(channel, ...args)` | 向创建当前自定义窗口的父窗口发送消息 | 仅在有自定义窗口/父子通道时成立 |

宿主当前是“一插件一窗口”：每个插件只有一个 `plugin-{plugin_id}` 窗口，已存在时复用。`validate_sync_caller` 依赖窗口 label 绑定 `plugin_id`，新增窗口必须有独立 label 与调用方校验，否则出现跨插件越权。

## 2. 权限模型（若实现）

- 新增 `window.create` 能力；每插件并发窗口数、总窗口数和内存占用必须有上限。
- 每个自定义窗口使用 `plugin-{plugin_id}-custom-{n}` 形式的 label，并在 `validate_sync_caller` 中映射回同一 `plugin_id`；禁止不同插件共享窗口 label。
- `sendToParent` 只能向同一插件的父窗口发送，不能跨插件；消息内容不得触发宿主特权操作。
- 关闭自定义窗口必须清理其 preload/runtime/同步会话；插件退出时关闭全部子窗口。
- 未声明权限返回 `403`；宿主未实现返回结构化 `501`。

## 3. 风险

1. **跨插件越权：** 新窗口 label 若未绑定 `plugin_id`，会绕过 `validate_sync_caller`，这是最高优先级风险。
2. **Electron 形状兼容面巨大：** `BrowserWindow` 的大部分属性/方法与 Tauri WebviewWindow 不同，逐个近似会长期产生“部分支持”的假象。
3. **窗口生命周期：** 子窗口关闭、崩溃、插件退出、主窗口隐藏时的行为需要完整定义。
4. **资源滥用：** 插件可创建大量窗口；需要上限与可观测性。
5. **`sendToParent` 无父窗口时无意义：** 在没有自定义窗口模型前，任何通道都是自造语义。

## 4. 本阶段决定

- **SPEC-025-R1（不实现）：** 两个成员本阶段不实现。`createBrowserWindow` 不得返回主窗口、插件窗口或伪造的 `BrowserWindow`；`sendToParent` 不得向主窗口或宿主发送消息。
- **SPEC-025-R2（失败契约）：** shim 安装结构化失败桩，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-025-R2`，`member` = 成员名，`nextStep` 说明“宿主当前为一插件一窗口，自定义窗口需独立 spec 与 label 校验”。
- **SPEC-025-R3（未来接口契约）：** 实现时 `createBrowserWindow` 返回具有官方 `BrowserWindow` 最小可用子集的句柄，并明确哪些成员不支持；`sendToParent` 仅在自定义窗口中可用，向父窗口派发官方消息形状。窗口 label、调用方校验与关闭清理 MUST 先于功能实现落地。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：跨插件 label 拒绝、窗口上限、关闭清理、父窗口消息隔离的端到端测试。
