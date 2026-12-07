# SPEC-021 — 按指令全局快捷键能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6h`、`SPEC-016-R4a`、`SPEC-016-R4b`；缺口分类 [`§4.7`](../verification/utools-api-gap-classification.md#47-全局快捷键2-个均为-b)
- **范围（2 个）：** `redirectHotKeySetting`、`getCmdHotKey`

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 |
| --- | --- | --- |
| `redirectHotKeySetting(cmdLabel, autocopy?)` | 打开该指令的全局快捷键设置界面，不创建或修改快捷键 | 按指令（feature/cmd）存储的全局快捷键模型 + 设置界面 + 冲突检测 |
| `getCmdHotKey(cmdLabel)` | 返回该指令已配置的全局快捷键；未设置返回 `null` | 同一份快捷键存储 |

宿主目前只有一个唤醒热键（Option+Space）和双修饰键边沿检测，没有“每插件每指令快捷键”概念；`redirectHotKeySetting` 没有任何可跳转的目标界面，`getCmdHotKey` 也没有可查询的存储。

## 2. 权限模型（若实现）

- 新增 `hotkey.configure` 能力；注册/修改全局快捷键必须由用户操作，插件只能请求跳转或读取。
- 快捷键冲突 MUST 在注册时检测并提示；插件卸载/禁用时释放其快捷键。
- `getCmdHotKey` 只返回本插件指令的配置，不能探测其他插件或宿主快捷键。
- 未声明权限返回 `403`；宿主未实现返回结构化 `501`。

## 3. 风险

1. **快捷键抢占：** 全局快捷键会在其他应用前台时触发插件，可能劫持输入。
2. **信息泄露：** 返回其他插件的快捷键或宿主热键会暴露用户配置；必须按 `plugin_id` 隔离。
3. **无设置界面即跳转：** 伪造跳转（打开主设置页但不定位）会让插件与用户都困惑，不如明确失败。
4. **系统级注册：** 与输入注入一样需要 macOS 事件监听与权限边界，需单独评估。

## 4. 本阶段决定

- **SPEC-021-R1（不实现）：** 两个成员本阶段不实现。`getCmdHotKey` **明确不得恒返回 `null`**，因为 `null` 是官方“未设置”分支，会被理解为“用户没有配置”，与“宿主不支持”无法区分。
- **SPEC-021-R2（失败契约）：** shim 安装结构化失败桩，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-021-R2`，`member` = 成员名，`nextStep` 说明“宿主尚无 per-cmd 快捷键存储与设置界面”。
- **SPEC-021-R3（未来接口契约）：** 实现时 `getCmdHotKey` 返回官方快捷键字符串或 `null`（仅当该指令确实未设置）；`redirectHotKeySetting` 打开对应指令的设置界面并返回官方声明值；不得以主设置页或空操作代替。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：快捷键注册/冲突/释放、跨插件隔离、设置界面定位的端到端测试。
