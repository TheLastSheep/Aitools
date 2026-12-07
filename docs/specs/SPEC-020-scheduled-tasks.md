# SPEC-020 — 定时任务能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-015-R6h`、`SPEC-016-R4a`、`SPEC-016-R4b`；缺口分类 [`§4.6`](../verification/utools-api-gap-classification.md#46-定时任务4-个均为-b)
- **范围（4 个）：** `onScheduleTrigger`、`requestSchedule`、`getSchedules`、`removeSchedule`

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 |
| --- | --- | --- |
| `onScheduleTrigger(callback)` | 定时任务触发时回调；插件未运行时由 Runtime 拉起插件并派发 | 持久化调度器、系统级定时唤醒（launchd 或应用内常驻调度）、插件进程拉起与 action 注入 |
| `requestSchedule(schedule)` | 向用户请求创建定时任务 | 调度持久化 + 用户确认 UI + 撤销入口 |
| `getSchedules()` | 返回本插件已创建的定时任务 | 同一份持久化存储与插件归属查询 |
| `removeSchedule(code)` | 删除指定任务，不存在时抛错 | 同上 |

宿主当前没有调度表、没有定时唤醒通道，也没有“插件未运行也能派发 action”的路径。只在内存里保存回调而不触发，等于静默承诺。

## 2. 权限模型（若实现）

- 新增 `schedule.manage` 能力；`onScheduleTrigger` 只负责接收，创建/删除必须经用户显式确认。
- 每个任务 MUST 记录 `plugin_id`、`code`、时间表达式、下次触发时间与最近一次结果；用户必须能在设置中查看和撤销。
- 插件被卸载/禁用时 MUST 删除其任务；宿主要限制每插件任务数与最小间隔，避免滥用。
- 未声明权限返回 `403`；宿主未实现返回结构化 `501`。

## 3. 风险

1. **长期驻留与后台执行：** 定时任务可在用户不知情时反复拉起插件，消耗电量并执行副作用。
2. **误触发破坏性动作：** 插件可能把定时回调用于清理、上传或外部写操作；需要用户可见的授权与审计。
3. **时间语义：** 时区、睡眠唤醒、错过的触发点（补跑/跳过）必须定义，否则同一表达式在不同机器上行为不同。
4. **进程生命周期：** 宿主是常驻启动器，但“插件未运行”时如何拉起、如何携带 action、如何防重入，均未设计。

## 4. 本阶段决定

- **SPEC-020-R1（不实现）：** 四个成员本阶段全部不实现；`getSchedules` **明确不得返回 `[]`**，因为空数组会被理解为“当前没有任务”，与“宿主不支持”无法区分。
- **SPEC-020-R2（失败契约）：** shim 必须为四个成员安装结构化失败桩：`name`/`code` = `capability_unavailable`，`spec` = `SPEC-020-R2`，`member` = 成员名，`nextStep` 说明“宿主尚无调度子系统，需先立项 SPEC-020”。`onScheduleTrigger` 也不得注册后静默不触发。
- **SPEC-020-R3（未来接口契约）：** 实现时 `requestSchedule` 返回官方声明的 Promise/回调结果；`getSchedules` 返回当前插件任务数组；`removeSchedule` 在任务不存在时抛错；`onScheduleTrigger` 只在真实调度触发时调用，并保证每次触发恰好一次。任何“保存回调但永不触发”的实现都不满足本条款。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：调度持久化重启恢复、睡眠唤醒、错过后补跑策略、插件未运行拉起、撤销与卸载清理的端到端测试；签名包手测前不得标记 accepted。
