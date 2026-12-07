# SPEC-019 — 输入注入、粘贴与拖拽能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6h`、`SPEC-015-R6i`、`SPEC-016-R4a`、`SPEC-016-R4b`；缺口分类 [`§4.5`](../verification/utools-api-gap-classification.md#45-粘贴输入模拟与拖拽6-个均为-b)
- **范围（6 个缺失成员）：** `hideMainWindowPasteText`、`hideMainWindowPasteFile`、`hideMainWindowPasteImage`、`simulateMouseDoubleClick`、`simulateMouseRightClick`、`startDrag`
- **相关已接成员（不在上述 6 个内，但同域）：** `simulateKeyboardTap`、`simulateMouseMove`、`simulateMouseClick`、`hideMainWindowTypeString`

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 | 系统权限 |
| --- | --- | --- | --- |
| `hideMainWindowPasteText` / `File` / `Image` | 隐藏启动器，把内容放到剪贴板，再向先前的前台应用注入 `⌘V`；当前窗口仍拥有焦点时返回 `false` | 原子化的“隐藏 → 焦点恢复 → 键盘注入”时序；文件/图片剪贴板格式；图片输入归一化（路径、Data URL、`Uint8Array`） | macOS Accessibility（CGEvent 注入） |
| `simulateMouseDoubleClick` / `RightClick` | 在物理像素坐标注入双击/右键 | CGEvent 鼠标事件注入 | macOS Accessibility |
| `startDrag` | 从插件页面发起跨应用文件拖拽 | `NSDraggingSession` 或等价原生拖拽会话；拖拽源窗口与文件只读暴露 | 无独立 TCC，但受文件访问边界约束 |
| `simulateKeyboardTap` / `Move` / `Click` | 单次键盘/鼠标注入 | 同上 | macOS Accessibility |
| `hideMainWindowTypeString` | 隐藏启动器后**模拟输入**文本到先前应用 | 同 `PasteText` | macOS Accessibility |

宿主当前没有任何 CGEvent 注入、辅助功能授权管理或原生拖拽会话；`aitools-native` 的 `hotkey.rs` 只做全局唤醒热键监听，不能反向注入。

## 2. 权限模型（若实现）

- 新增显式能力族：`input.inject`（键盘/鼠标）、`input.paste`（隐藏并粘贴）、`input.drag`（跨应用拖拽）。
- 三个能力 MUST 由用户在宿主设置中单独开启，默认关闭；开启前 MUST 检查并引导授予 macOS Accessibility，授权状态变化需要实时反映。
- 插件 manifest 必须声明对应权限；v1 `plugin.json` 不得因兼容模式自动获得该能力。
- 每次跨应用注入 MUST 在日志中记录 `plugin_id`、成员名、时间与成败，不记录注入的文本/图片内容。
- 未授权时 MUST 返回 `403`（权限未声明）或结构化 `501`（宿主未实现），不得返回 `true`、空对象或静默降级。

## 3. 风险

1. **任意 UI 控制：** 输入注入可以点击系统对话框、确认破坏性操作、操作其他应用。必须有用户可见的授权与撤销入口。
2. **剪贴板内容泄露：** `Paste*` 会把插件内容写入系统剪贴板；官方语义本身如此，但宿主必须在文档与设置中明示。
3. **焦点时序：** 官方要求“当前窗口仍有焦点则失败”。没有可靠的先前前台应用快照时，注入会落到错误窗口。
4. **拖拽绕过只读边界：** `startDrag` 把本地路径交给目标应用，可能外泄插件本不应读取的文件；需要路径白名单或用户确认。
5. **平台差异：** Accessibility 授权、CGEvent 权限与 `NSDraggingSession` 均不可在 CI 中自动验证，只能以签名包手测作为验收证据。

## 4. 本阶段决定

- **SPEC-019-R1（不实现）：** 本节 6 个缺失成员与 3 个 `simulate*`、`hideMainWindowTypeString` 在本阶段一律不实现、不近似、不返回成功。缺失成员在 shim 中注册为结构化失败桩；已接成员由宿主返回结构化 `501`。
- **SPEC-019-R2（失败契约）：** 所有成员失败时 MUST 抛出 `Error`，并带有：
  - `name` / `code` = `capability_unavailable`
  - `spec` = `SPEC-019-R2`
  - `member` = 官方成员名（如 `hideMainWindowPasteText`）
  - `nextStep` = 一句可执行的替代方案或待办
  - 人类可读 `message` 说明“需要 Accessibility 与输入注入能力，本宿主未实现”。

  已接成员的宿主响应体 MUST 同时包含 `error: true`、`name: "capability_unavailable"`、`spec: "SPEC-019-R2"`；shim MUST 把这些字段原样挂到抛出的 `Error` 上。
- **SPEC-019-R3（`hideMainWindowTypeString` 收敛为 501）：** 撤销此前的“写剪贴板”近似。该成员 MUST NOT 再隐藏窗口、写入剪贴板或返回 `true`；它 MUST 返回与本节一致的结构化 `501`，`nextStep` 明确给出两条显式替代路径：`window/hideMainWindow` + `clipboard/copyText`（用户自行粘贴）。理由：近似行为让插件误以为文本已经输入到目标应用，属于静默语义伪造。`SPEC-015-R6h`/`R6i` 与缺口分类同步更新。
- **SPEC-019-R4（未来接口契约）：** 实现时必须保持官方返回类型：`hideMainWindowPaste*` 返回 `boolean`，`simulate*` 返回 `void`/官方声明值，`startDrag` 按官方声明返回；`PasteText` 空文本、`PasteFile` 文件不存在、`PasteImage` 无效输入、当前窗口仍有焦点时返回 `false`，其余宿主级失败抛错。坐标一律按物理像素解释。

## 5. 验证

- 本阶段回归：`spec_015_r6h_native_id_is_opaque_and_host_answers_replace_the_gaps`（宿主 `501` + `name`/`spec`）、`spec_016_r4b_unavailable_members_are_structured_and_complete`（shim 桩完整性）、`spec_016_r4b_capability_errors_carry_code_spec_and_member`（错误形状）。
- 未来实现的前置验收：签名包上的 Accessibility 授权/撤销、焦点时序、剪贴板恢复与跨应用拖拽手测；在此之前不得标记为 accepted。
