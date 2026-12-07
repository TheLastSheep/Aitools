# SPEC-023 — 屏幕捕获、取色与捕获源能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6h`、`SPEC-016-R4a`、`SPEC-016-R4b`；缺口分类 [`§4.4`](../verification/utools-api-gap-classification.md#44-屏幕与显示器6-个3-个-b3-个已实现)
- **范围（3 个缺失成员）：** `captureDisplay`、`screenColorPick`、`desktopCaptureSources`
- **相关已接成员（同域）：** `screenCapture`（已为结构化 `501`）

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 | 系统权限 |
| --- | --- | --- | --- |
| `captureDisplay(options?)` | 返回显示器截图数组 `DisplayCapture[]`，图片尺寸为物理像素 | 显示器枚举 + ScreenCaptureKit/CGDisplayStream 截图 + PNG/JPEG 编码 | macOS 屏幕录制 TCC |
| `screenColorPick()` | 进入全局取色模式，用户选色后返回 `PickColor`（Promise 与回调） | 交互式取色覆盖层 + 屏幕像素读取 + 焦点管理 | 屏幕录制/取色权限 |
| `desktopCaptureSources(options?)` | 返回可用于录屏的窗口与显示器来源，配合 `getUserMedia` | 窗口枚举（标题/图标/缩略图）+ 媒体源标识 | 屏幕录制 TCC |
| `screenCapture` | 用户框选区域后返回 Data URL | 交互式框选 + 截图 | 屏幕录制 TCC |

宿主已有真实显示器枚举（`NSScreen`），但没有截图、取色覆盖层或捕获源枚举；`screenCapture` 已撤销剪贴板图回退并返回 `501`。

## 2. 权限模型（若实现）

- 新增 `screen.capture` / `screen.colorPick` / `screen.sources` 能力族；每次截图或取色 MUST 有用户可见的触发（菜单、快捷键或明确确认），不得由插件静默抓屏。
- 宿主 MUST 在首次使用时检查“屏幕录制”授权，并提供跳转系统设置的说明；授权被撤销后立即失败。
- 捕获结果只返回给发起插件；不得写入全局缓存、日志或剪贴板。
- `desktopCaptureSources` 返回窗口标题属于高敏感信息，必须单独权限并避免默认返回全部标题。
- 未声明权限返回 `403`；宿主未实现返回结构化 `501`。

## 3. 风险

1. **静默抓屏：** 屏幕可能包含凭据、聊天、验证码；抓屏必须用户可见且可撤销。
2. **窗口标题枚举：** 等于把用户所有窗口标题交给插件，属高敏感信息泄露。
3. **取色抢占焦点：** 全局取色模式会改变当前前台应用与输入焦点，需要明确退出与取消语义。
4. **物理像素与 DIP 混淆：** 官方 `DisplayCapture` 使用物理像素；错误换算会让插件截取错误区域。
5. **TCC 无法自动化：** 屏幕录制授权与取色交互只能在签名包上人工验收。

## 4. 本阶段决定

- **SPEC-023-R1（不实现）：** 三个缺失成员本阶段不实现；`screenCapture` 继续保持结构化 `501`（剪贴板图近似已移除）。不得用 `clipboard/readImage`、`getAllDisplays` 或空数组近似。
- **SPEC-023-R2（失败契约）：** shim 为三个成员安装失败桩，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-023-R2`，`member` = 成员名，`nextStep` 说明“需屏幕录制授权与截图/取色管线”。已接的 `screenCapture` 在宿主响应中携带同一 `name` 与 `spec`。
- **SPEC-023-R3（未来接口契约）：** 实现时 `captureDisplay` 返回官方 `DisplayCapture[]`（物理像素、真实显示器标识）；`screenColorPick` 同时支持 Promise 与回调，取消时按官方行为返回；`desktopCaptureSources` 返回官方来源形状并遵守窗口标题权限；`screenCapture` 恢复为交互式框选并返回 Data URL。任何字段不得伪造。

## 5. 验证

- 本阶段：`spec_015_r6h_native_id_is_opaque_and_host_answers_replace_the_gaps`、`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：签名包屏幕录制授权/撤销、取色取消、窗口标题权限、物理像素尺寸的端到端手测。
