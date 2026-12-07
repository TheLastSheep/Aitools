# SPEC-022 — 回收站（`shellTrashItem`）能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6h`、`SPEC-016-R4a`、`SPEC-016-R4b`；缺口分类 [`§4.3`](../verification/utools-api-gap-classification.md#43-回收站1-个b)
- **范围（1 个）：** `shellTrashItem(fullPath)`

## 1. 官方语义与依赖

官方语义：把指定文件或文件夹移入系统回收站（d.ts 3367-3371）。正确实现依赖 macOS `NSFileManager.trashItemAtURL`（或 `FileManager.trashItem`）等价的原生能力。

宿主当前只有 `shell/openPath`、`shell/showItemInFolder` 等只读/打开类操作，`aitools-native` 没有回收站封装。

## 2. 降级路径评估（文件系统移动）

本阶段专门评估了“不申请系统权限，直接用 `std::fs::rename` 移到 `~/.Trash`”的可行性：

| 维度 | `std::fs::rename` 到 `~/.Trash` | 官方/原生回收站 |
| --- | --- | --- |
| 删除后可在 Finder“放回原处” | 否；丢失原始路径元数据 | 是 |
| 跨卷（外接盘、网络卷） | `rename` 失败；需要逐卷 `.Trashes` | 原生处理 |
| 文件名冲突 | 需要自行生成唯一名，规则与 Finder 不同 | 原生处理 |
| 符号链接 | 可能移动链接目标或链接本身，语义易错 | 原生按 URL 处理 |
| 权限/沙箱 | 需绕过 TCC 保护的目录，可能产生半失败 | 由系统统一授权 |
| 破坏性 | 高；路径校验错误会移动用户真实文件 | 高，但系统提供可恢复语义 |

结论：文件系统移动**只能实现“看起来删除了”，不能实现官方回收站语义**，且引入真实的用户数据风险。它属于不可接受的伪降级，不是可接受的近似。

## 3. 权限模型（若实现）

- 新增 `shell.trash` 能力；每次调用 MUST 由用户显式确认（展示完整路径与文件类型），或由用户在设置中为本插件一次性授权。
- 路径 MUST 规范化并拒绝：空串、根目录、`~/.Trash` 自身、符号链接逃逸、插件目录之外的未确认路径。
- 失败 MUST 返回官方错误信息（字符串）或抛出宿主错误，不得返回“已删除”而实际未移动。
- 插件目录仍保持零写入（`INV-ZTOOLS-IMMUTABLE`）；回收站操作只针对用户指定路径。

## 4. 本阶段决定

- **SPEC-022-R1（不做文件系统降级）：** 不实现 `std::fs::rename`/复制后删除等近似路径。理由见 §2：无法保留“放回原处”、跨卷与冲突处理不一致，且会移动真实用户数据。
- **SPEC-022-R2（结构化失败）：** `shellTrashItem` 在 shim 中安装失败桩，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-022-R2`，`member` = `shellTrashItem`，`nextStep` 说明“需原生 `NSFileManager.trashItem` + 用户确认；当前无降级实现”。
- **SPEC-022-R3（未来接口契约）：** 实现时返回官方声明值（成功/失败字符串或 Promise），失败不得静默；每次破坏性调用必须有审计记录（路径、结果、`plugin_id`），不记录文件内容。签名包手测覆盖文件、目录、跨卷、符号链接、冲突名与无权限路径后才能 accepted。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 本阶段**不**新增任何移动/删除用户文件的测试或实现。
