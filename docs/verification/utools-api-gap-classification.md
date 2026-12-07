# uTools / zTools API 缺口逐项归类（探针 68 个缺失成员 + 2 个桩 + ubrowser 专项；其中 4 个已实现）

本文件回答四个问题：探针报告的 68 个缺失成员各自属于哪一类、两个桩（`onDbPull`、`getUser`）为什么保持桩、`ubrowser` 系列是否属于可做范围、以及"已接通道"的成员在真实宿主里到底成不成立。

**更新记录**：本文件最初在"A 类为 0、无实现批次"的状态下写成。此后按用户指定的顺序推进了三个**非破坏性**批次（`getWindowType` → `getFileIcon` 真实化 → 显示器真实化 → `findInPage` 显式失败 → 权限门补齐），因此 §2 的计数、§3 硬规则 3、§4.1 / §4.4 的归类、§7 的真实性审计、§8 的改动与门禁、§9 的后续顺序都已按**实现后的实际状态**改写；原始判定逻辑与未实现成员的依赖/风险描述保持不变。

## 1. 依据与边界

- 官方基线：`utools-api-types@8.0.0` 的 `package/utools.api.d.ts`（MIT）。本次会话的提取副本位于会话目录 `verification/batch5/package/utools.api.d.ts`，下文所有 `d.ts NNNN` 行号都指该副本。
- 探针结果：`verification/batch5/utools-api-runtime-probe.json`。147 个官方成员中 **66** 个路由到宿主 op、**68** 个缺失、**4** 个本地生命周期注册器、**2** 个真桩、**7** 个在到达宿主前校验参数。三个实现批次之后用同一探针对当前 shim 重跑（`verification/batch8/`）得到 **70** wired / **64** missing，差额正好是本阶段实现的 4 个成员。
- 宿主实现：`crates/tauri-plugin-aitools/src/session_ops.rs`（op 分发与各 `exec_*`）、`session.rs::check_sync_permission`、`protocols.rs::handle_sync_request_with_session`、`plugin_window.rs`、`crates/aitools-native/src/*`、`crates/aitools-js-bridge/src/shim.rs`。
- 判定方式：只读源码与官方类型声明。不运行插件、不启动应用、不替换应用、不写任何真实数据或真实 profile。
- 必须随数字一起引用的探针限制：无参调用不等于语义等价；"wired" 只证明请求能到达宿主通道；探针里的返回值来自返回 `null` 的假宿主，因此下文关于"真实可用性"的结论来自源码阅读，不是来自探针。

## 2. 结论

| 归类 | 数量 | 含义 |
| --- | --- | --- |
| A：可在现有宿主 op 上安全实现 | **0** | 不需要新增宿主能力、不涉及系统权限、且语义不需要猜测 |
| B：必须新增宿主能力或涉及系统权限 | **21** | 列出依赖与风险，本阶段不实现 |
| C：确认不做 | **43** | 窗口模型前提不成立（1）、账号 / 支付 / 云同步（4）、uBrowser 管理（3）、`utools.ubrowser.*`（35） |
| 已实现（此前归为 B） | **4** | `getWindowType`、`getDisplayMatching`、`screenToDipRect`、`dipToScreenRect`：本阶段补齐宿主能力后实现，条款见 `SPEC-015-R6e` / `SPEC-015-R6f` |

- 68 个缺失成员中，**没有一个**能落到 A 类。原因不是"没时间"，而是相邻 op 不存在、是空操作、或是伪造数据（证据见 §7）；在这些 op 上"补一个成员"只会把不支持伪装成能用。
- 4 个成员从 B 移出并已实现：它们原先被归为 B 的唯一原因是"依赖宿主窗口模型决策"或"依赖真实显示器枚举"，而这两项都不需要新的系统权限，因此可以在本阶段非破坏性地补齐。剩余 21 个 B 类成员全部依赖新的系统权限（辅助功能 / 屏幕录制）、新的持久化子系统（定时任务、插件目录）或独立 spec（回收站、拖拽），保持不动。
- 两个桩：保持桩，理由与未来方案见 §5。
- `ubrowser`：本阶段不做，需要独立 spec、引擎选型与安全边界先行，见 §6。
- 额外发现（§7）：探针计为 wired 的 66 个成员里，原有 **16** 个在真实宿主中不产生官方语义；本阶段已真实化其中 **10** 个（`getFileIcon` / `getFileIconAsync`、六个显示器成员、两个 `findInPage` 系列改为显式失败），**仍有 5 个**不成立（三个 `simulate*`、`screenCapture`、`getNativeId`）；`hideMainWindowTypeString` 的剪贴板近似已于 2026-12-07 撤销并收敛为结构化 `501`（`SPEC-019-R3`）。这直接说明"66 个 wired"不能当作可用率引用。

## 3. 判定规则

- **A（可直接实现）**：官方语义可由现有宿主 op 完整满足；不需要新原生能力、不需要系统授权、不需要新增权限族；实现后不需要用"看起来合理的空值"填补。
- **B（需新增能力）**：缺宿主能力、缺系统权限、缺持久化/UI 子系统，或语义需要宿主先做产品决策。必须列出依赖与风险。
- **C（确认不做）**：依赖账号、支付、云同步或 uTools 专有子系统；或前提能力不存在且无法诚实近似。

三条硬规则：

1. **不猜语义**：相邻 op 存在但语义不同、是空操作或返回伪造数据时，不得复用或在其上"推导"新成员。
2. **不静默降级**：不得用 `[]`、`null`、恒等坐标、恒 `true` 等"看起来成功"的值冒充支持。缺失成员保持 `undefined`，插件调用时如实抛错。
3. **不越权**：新增能力必须落在权限模型内。`session.rs::check_sync_permission` 现已改为**失败关闭**（`SPEC-016-R4a`）：op 必须命中 `session::required_permissions_for_op` 的已知表，未知 op 一律 403；v1 `plugin.json` 插件只在**已枚举的已知 op** 上保持兼容放行，不再无条件通过。原先的两处缺口（v1 直接放行、未列出 op 落入 `_ => &[]` 默认分支）已修复并有回归测试（`sync_surface_tests.rs` 的 `spec_016_r4a_*`）。
   2026-12-07 复核：原剩余两点也已关闭——未知 `plugin_id` 现在返回 403；preload 侧 `SessionHostBridge` 全部以 `check_permissions: true` 调用。回归测试 `spec_016_r4a_unknown_plugins_and_the_preload_bridge_are_fail_closed`。

## 4. 逐项归类（探针的 68 个缺失成员：21 个 B、43 个 C、4 个已实现）

### 4.1 窗口模型（3 个：1 个 B、1 个 C、1 个已实现）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `getWindowType()` | 返回 `"main" \| "detach" \| "custom"`（d.ts 3165-3172） | **已实现**（`SPEC-015-R6e`） | 窗口模型已定：宿主只有两类真实窗口——启动器主窗口（label `main`）与每插件唯一的 `plugin-{plugin_id}` 窗口；后者既不是主窗口，也不是 `createBrowserWindow` 产生的自定义窗口，因此按官方枚举映射为 `detach`（子输入框与 `hideMainWindow` 在该窗口上仍可用，与主窗口不同）。`window/getWindowType` 从**真实调用方 label** 推导（`session_ops.rs::window_type_for_caller_label`）：`main` → `"main"`，`plugin-<id>` → `"detach"`，任何其他 label 返回 500 并指名该 label，**不伪造 `custom`**。测试：`sync_surface_tests.rs::spec_015_r6e_window_type_reports_the_detached_plugin_window`（含 `"dsh"`、`plugin-`、`plugin-a/b`、空串等非法 label 的 500）与 `aitools-js-bridge` 的 `spec_015_r6e_find_in_page_fails_explicitly_instead_of_returning_false`（四个全局一致）。 |
| `createBrowserWindow(url, options?, callback?)` | 创建自定义窗口，返回 uTools 托管的 `BrowserWindow`，"大部分属性和方法与 Electron BrowserWindow 保持一致"（d.ts 3138-3150） | B | 依赖多窗口宿主能力（每插件 N 个窗口、父子消息通道、Electron `BrowserWindow` 形状兼容层）。风险：宿主当前"一插件一窗口"；`validate_sync_caller` 用窗口 label 绑定 `plugin_id`，新增窗口必须有独立 label 与调用方校验，否则出现跨插件越权；Electron 形状的 API 面很大，逐一兼容等于长期维护负担。 |
| `sendToParent(channel, ...args)` | 向创建当前自定义窗口的父窗口发送消息（d.ts 3157-3161） | C | 语义前提是自定义窗口。宿主没有自定义窗口，任何实现都只能自造通道，属于猜测语义。 |

### 4.2 插件目录（2 个，均为 B）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `getPluginLocalDataPath()` | 返回插件本地数据目录，目录不存在时自动创建（d.ts 3303-3311） | B | 依赖宿主定义"每插件数据目录"布局。仓库中不存在任何 per-plugin 数据目录概念（插件数据只进 LMDB；`aitools-native` 与插件 crate 都没有该路径）。必须放在插件目录之外，因为 `INV-ZTOOLS-IMMUTABLE` 保证插件目录零写入（`node_runtime.rs` 510）。风险：目录创建是写盘行为，需要明确路径、清理策略、配额与迁移；不得落在 `plugin_dir` 内。 |
| `getPluginTempPath()` | 返回插件临时目录，目录不存在时自动创建（d.ts 3314-3321） | B | 同上。额外风险：临时目录需要生命周期与清理策略，否则等同永久存储。 |

### 4.3 回收站（1 个，B）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `shellTrashItem(fullPath)` | 把指定文件或文件夹移入系统回收站（d.ts 3367-3371） | B | 依赖 macOS `NSFileManager.trashItemAtURL`（或等价）原生能力；`aitools-native` 目前没有回收站能力。风险：**破坏性操作**，会移动用户文件，需要独立权限、路径与符号链接校验、用户可见性。不用 `shell/openPath` 等相邻 op 近似。 |

### 4.4 屏幕与显示器（6 个：3 个 B、3 个已实现）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `captureDisplay(options?)` | 返回显示器截图数组（`DisplayCapture[]`，图片尺寸为物理像素；d.ts 3516-3523、1355-1366） | B | 依赖真实显示器枚举 + 屏幕录制能力，macOS 需"屏幕录制" TCC 授权。风险：插件可静默抓屏（凭据、聊天内容），必须独立权限 + 用户可见提示。相邻 op `system/screenCapture` 现在显式 `501`（`SPEC-015-R6h`），语义完全不同，不可复用。 |
| `screenColorPick()` | 进入屏幕取色模式，用户选色后返回 `PickColor`，支持 Promise 与回调（d.ts 3539-3549） | B | 依赖交互式取色 UI + 屏幕录制/取色权限。风险：同上，且是全局交互，会抢占焦点。 |
| `getDisplayMatching(rect)` | 返回与矩形重叠面积最大的显示器（d.ts 3574-3578） | **已实现**（`SPEC-015-R6f`） | 依赖的真实显示器枚举已补齐：`aitools_native::display::list_displays()` 读 `NSScreen`（真实 `CGDirectDisplayID`、`frame` / `visibleFrame`、`backingScaleFactor`、`localizedName`），`matching_display` 取重叠面积最大者，无重叠时回退到最近的显示器。答案保留官方 `Display` 字段并额外给出 `size`，**不再输出伪造的 `touchSupport`**。测试：`aitools-native` 的 `spec_015_r6f_display_selection_and_conversions_are_pure_and_invertible` + `sync_surface_tests.rs::spec_015_r6f_display_ops_never_return_placeholder_metrics`。 |
| `screenToDipRect(rect)` | 屏幕物理像素区域 → DIP 区域（d.ts 3595-3599） | **已实现**（`SPEC-015-R6f`） | 换算按**显示器自身原点**缩放（`screen_to_dip_rect`），并按请求矩形的左上角决定归属显示器（物理输入走逆映射后的最近显示器）。不再是恒等变换。 |
| `dipToScreenRect(rect)` | 屏幕 DIP 区域 → 物理像素区域（d.ts 3602-3606） | **已实现**（`SPEC-015-R6f`） | 同上（`dip_to_screen_rect`），与 `screenToDipRect` 互为可逆映射。 |
| `desktopCaptureSources(options?)` | 返回可用于录屏的窗口与显示器来源，配合 `getUserMedia` 使用（d.ts 3609-3615） | B | 依赖窗口枚举 + 屏幕录制权限 + 渲染进程侧媒体能力。风险：等于把"枚举用户所有窗口标题"的能力交给插件，属高敏感信息。 |

### 4.5 粘贴、输入模拟与拖拽（6 个，均为 B）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `hideMainWindowPasteText(text)` | 复制文本并执行粘贴；`text` 为空或调用时当前窗口仍拥有焦点则返回 `false`（d.ts 3618-3627） | B | 依赖原子化的"隐藏主窗口 → 焦点回到目标应用 → 注入 ⌘V"（CGEvent + 辅助功能权限）。风险：相邻 op 组合（`window/hideMainWindow` + `clipboard/copyText`）只完成复制，**不产生粘贴**；`system/simulateKeyboardTap` 显式 `501`（`SPEC-015-R6h`），无法用来补齐粘贴；官方还要求"当前窗口仍有焦点则失败"的时序判定。 |
| `hideMainWindowPasteFile(filePath)` | 复制文件并执行粘贴；文件不存在或当前窗口仍有焦点则返回 `false`（d.ts 3630-3639） | B | 同上，另需文件存在性校验与多文件剪贴板格式。 |
| `hideMainWindowPasteImage(image)` | 复制图像并执行粘贴；接受图片路径、Data URL 或 `Uint8Array`（d.ts 3642-3651） | B | 同上，另需图像输入归一化与无效数据判定。 |
| `simulateMouseDoubleClick(x, y)` | 模拟鼠标左键双击，坐标为物理像素（d.ts 3813-3818） | B | 依赖 CGEvent 注入 + 辅助功能权限。风险：相邻 op `system/simulateMouseClick` 显式 `501`（`SPEC-015-R6h`），在其上"加双击"等于在未实现的输入注入上包一层；输入注入可被用于点击任意系统 UI。 |
| `simulateMouseRightClick(x, y)` | 模拟鼠标右键单击，坐标为物理像素（d.ts 3821-3826） | B | 同上。 |
| `startDrag(filePath)` | 从插件发起文件拖拽，拖到其他应用窗口（d.ts 3669-3675） | B | 依赖原生拖拽会话（`NSDraggingSession` / Tauri 拖拽 API）；`aitools-native` 无拖拽能力。风险：跨应用拖拽会绕过"文件只读暴露"的边界，需要路径白名单或用户确认。 |

### 4.6 定时任务（4 个，均为 B）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `onScheduleTrigger(callback)` | 定时任务触发时调用；插件未运行时由 Runtime 启动插件并触发（d.ts 3095-3102） | B | 依赖调度子系统 + 进程拉起。风险：只注册回调而永不触发等于"静默承诺"；宿主没有调度器，也没有"拉起插件并注入 action"的路径。 |
| `requestSchedule(schedule)` | 向用户请求创建定时任务（d.ts 3770-3774） | B | 依赖调度持久化 + 用户确认 UI。风险：插件可申请后台定时执行，属长期驻留能力，必须用户确认且可撤销。 |
| `getSchedules()` | 返回当前插件已创建的定时任务列表（d.ts 3777-3779） | B | 依赖同上。**明确不实现为 `[]`**：宿主没有调度存储，返回空数组等于声称"你没有定时任务"，与"不支持"无法区分。 |
| `removeSchedule(code)` | 删除指定定时任务，任务不存在时抛出异常（d.ts 3782-3785） | B | 依赖同上。 |

### 4.7 全局快捷键（2 个，均为 B）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `redirectHotKeySetting(cmdLabel, autocopy?)` | 仅跳转快捷键设置界面，不创建或修改快捷键（d.ts 3885-3898） | B | 依赖按指令的全局快捷键设置界面。风险：宿主只有单一唤醒热键与双修饰键边沿检测（`aitools-native/src/hotkey.rs`），没有 per-cmd 快捷键配置，跳转目标不存在。 |
| `getCmdHotKey(cmdLabel)` | 返回该指令配置的全局快捷键，未设置返回 `null`（d.ts 3901-3905） | B | 依赖 per-cmd 快捷键存储。**明确不实现为 `null`**：宿主无该存储，恒返回 `null` 等于声称"用户没设置任何快捷键"。 |

### 4.8 媒体处理（2 个，B，建议不做）

| 成员 | 官方语义 | 归类 | 依赖 / 风险 |
| --- | --- | --- | --- |
| `sharp(input?, options?)` | 创建可链式调用的 `Sharp` 实例（d.ts 3936-3949） | B | 依赖完整图像处理管线；`aitools-native` 只有 `render_app_icon_png_128` 的缩放能力（`app_catalog.rs` 469）。风险：API 面巨大（链式 + 数十算子 + 动图/拼接），逐个近似会长期产生"部分支持"的假象。 |
| `runFFmpeg(args, onProgress? \| options?)` | 执行 FFmpeg 命令行，返回带 `kill()` / `quit()` 的 `FFmpegProcess`（d.ts 3955-3980） | B | 依赖内置 ffmpeg 二进制 + 进程管理 + 进度流。风险：**插件可控的任意进程参数**（读写任意路径、覆盖文件、长时间占用），在没有沙箱与路径约束前属高危能力。宿主确实有一个执行 shell 的宿主侧 AI 工具（`os.shell.run`，`lib.rs` 729-757），但它只服务宿主 AI 规划器；插件侧 `ai/chat` 不带工具执行（`session_ops.rs` 972-1034），因此不能被复用为 `runFFmpeg` 的通道。 |

### 4.9 账号、付费与云同步（4 个，均为 C）

| 成员 | 官方语义 | 归类 | 不可做原因 |
| --- | --- | --- | --- |
| `isPurchasedUser()` | 返回 uTools 购买授权状态：`false` / `true` / 到期时间字符串（d.ts 3983-3991） | C | 依赖 uTools 账号与支付授权。本项目不迁移账号、登录态、密钥，也不代理 uTools 身份；任何本地伪造值都会让付费插件误判授权。 |
| `openPurchase(options, callback?)` | 打开插件购买弹窗（d.ts 3994-4002） | C | 同上（支付链路）。 |
| `db.replicateStateFromCloud()` | 返回数据从云端拉取到本地的状态（d.ts 4104-4111） | C | 宿主没有云同步，"拉取完成"这一状态不存在，返回任何常量都是伪造。 |
| `db.promises.replicateStateFromCloud()` | 同上的 Promise 版本（d.ts 4213-4220） | C | 同上。 |

### 4.10 uBrowser 管理（3 个，均为 C）

| 成员 | 官方语义 | 归类 | 不可做原因 |
| --- | --- | --- | --- |
| `getIdleUBrowsers()` | 返回当前空闲的 uBrowser 窗口集合（d.ts 3909-3915） | C | 依赖 ubrowser 子系统（§6）；返回 `[]` 会与"没有空闲窗口"混淆。 |
| `setUBrowserProxy(config)` | 设置 uBrowser 网络代理，对该插件所有 uBrowser 生效（d.ts 3918-3926） | C | 依赖 ubrowser；且插件可控代理等于流量劫持面。 |
| `clearUBrowserCache()` | 清理 uBrowser 使用的缓存数据（d.ts 3929-3933） | C | 依赖 ubrowser 缓存目录，宿主无对应数据。 |

### 4.11 `utools.ubrowser.*`（35 个，均为 C）

`run`、`goto`、`userAgent`、`viewport`、`device`、`click`、`dblclick`、`mousedown`、`mouseup`、`hover`、`press`、`focus`、`input`、`value`、`check`、`scroll`、`file`、`drop`、`paste`、`download`、`evaluate`、`css`、`wait`、`when`、`endWhen`、`markdown`、`screenshot`、`pdf`、`cookies`、`setCookies`、`removeCookies`、`clearCookies`、`show`、`hide`、`devTools`。

官方形态（d.ts 2489-3052）：`UBrowser` 是一个链式操作队列，`run(options?)` / `run(windowId)` 才真正执行并返回 `[...results, UBrowserWindowInstance | null]`。整体评估见 §6。

## 5. 两个桩的结论

### 5.1 `onDbPull(callback)` —— 保持桩

- 官方语义（d.ts 3128-3134）：当插件数据通过 uTools 数据同步机制从其他设备更新到当前设备时触发，回调收到 `DbDoc[]`。
- 决定：保持当前空实现（`shim.rs` 666 的 `onDbPull() {}`）。
- 理由：
  1. 宿主没有云同步，"拉取完成"这一事件在物理上不存在。
  2. 用 `[]` 触发一次等于谎报"已同步完成"，是最坏的静默降级。
  3. 让它抛错会在插件加载期打断原本可用的插件。
  4. 账号与云能力明确不在范围内。
- 可行方案（未来，需先写 spec）：把回调存入生命周期桶，由**宿主真实同步事件**派发，而不是由 shim 自行触发；派发前必须能证明数据确实来自远端变更。同步子系统落地前不实现。
- 现状风险提示：当前实现连回调都不保存，因此将来宿主事件无法派发。若将来要做同步，第一步是把注册接住（保持"永不触发"的对外行为不变），这一步本身也需要 spec 条款与奇偶测试。

### 5.2 `getUser()` —— 保持桩（返回 `null`）

- 官方语义（d.ts 3405-3411）：已登录返回 `UserInfo`（`avatar` / `nickname` / `type: "member" | "user"`，d.ts 1326-1341），未登录返回 `null`。
- 决定：保持返回 `null`（`shim.rs` 1027-1029）。
- 理由：宿主没有账号体系，而 `null` 正是官方"未登录"分支，**这不是伪造**。反之编造 `UserInfo` 会让插件把本地身份误当 uTools 身份，且会员类型无法诚实填写。
- 未来方案：若本应用将来有自己的账号体系，`getUser` 必须映射**本应用**身份并单独立 spec；禁止复用或代理 uTools 令牌与身份。

## 6. `ubrowser` 专项评估

**范围判定：本阶段不做。** 不是"永远不做"，而是需要独立 spec、引擎选型与安全边界先行。

### 6.1 官方形态

- `UBrowser`（d.ts 2489-3052）是链式操作队列，`run(options?)` 或 `run(windowId)` 才执行；覆盖导航、UA/视口/设备、鼠标与键盘、输入与表单、滚动、上传/拖放/粘贴、下载、`evaluate`、CSS 注入、等待与条件块（`when` / `endWhen`）、Markdown 抽取、截图、PDF、Cookie 读写、显示/隐藏、devTools。
- `UBrowserWindowOptions`（d.ts 1914-2044）只有窗口外观与位置，**没有 session / partition 隔离项**；`UBrowserWindowInstance`（d.ts 2046-2075）只有 `id` / `url` / `title` / `width` / `height` / `x` / `y`。

### 6.2 需要的宿主能力（当前全部缺失）

1. 每插件可创建多个受控浏览器实例。宿主现在每插件只有一个 `plugin-{plugin_id}` 窗口，且已有窗口会被复用（`plugin_window.rs` 174-206）。
2. 自动化通道：元素查询、页面内鼠标/键盘合成、JS 求值、CSS 注入、轮询等待、条件队列。宿主没有 CDP 类通道。
3. 下载管理器与路径约束；截图与 PDF 渲染；Markdown 抽取；Cookie 存储读写；devTools；代理配置；空闲窗口注册表（`getIdleUBrowsers`）。
4. 资源与生命周期：并发上限、超时、内存/CPU 上限、崩溃恢复、随插件退出清理。

### 6.3 安全边界（必须先写进 spec）

1. **任意源导航 = SSRF 与内网探测面。** `evaluate` / `markdown` / `screenshot` 让插件能读回页面内容，因此需要源策略（拒绝 loopback / link-local / 元数据端点，或显式白名单）并考虑 DNS rebinding。
2. **`evaluate` + `cookies` 组合等于"以用户登录态在任意站点操作"。** 必须每插件独立 Cookie 罐，禁止共享用户浏览器 profile。注意官方 `UBrowserWindowOptions` 没有 partition 项，即上游本身共享 profile——照抄既不安全也不兼容，必须偏离，这一点要写进 spec。
3. **`download(url, savePath)` 与 `file()` / `drop()` 的本地路径由插件提供。** 存在路径穿越、覆盖已有文件、上传本地文件外泄的风险；必须限定在插件数据目录、拒绝已存在文件、限制大小，上传需用户确认。
4. **`setUBrowserProxy` 让插件改写流量出口。** 需要用户批准或直接拒绝。
5. **权限门。** `check_sync_permission` 现已失败关闭（`SPEC-016-R4a`），ubrowser 需要新的 `browser.*` 族并落在已知 op 表内；未知 `plugin_id` 与 preload 通道两点已于 2026-12-07 关闭（§3）。ubrowser 仍须使用新的 `browser.*` 族并留在已知 op 表内。
6. **调用方绑定。** `validate_sync_caller` 用窗口 label 绑定 `plugin_id`；新的浏览器窗口需要自己的 label 与校验，否则跨插件越权。
7. **`devTools`** 会把自动化面直接暴露给用户，需要单独开关。

### 6.4 结论

本阶段不实现、不近似、不返回空集合。`getIdleUBrowsers` / `setUBrowserProxy` / `clearUBrowserCache` 一并保持缺失（§4.10）。

## 7. 已接通道成员的真实性审计（批次前 66 个 wired，批次后 70）

批次前探针把 66 个成员计为 wired。审计结论分两部分：**5 个仍不产生官方语义**（§7.1），**10 个已在本阶段真实化**（§7.2）。另有 `hideMainWindowTypeString` 从“已接但近似”转为“未实现的结构化 501”，不再计入 wired 有效性。

### 7.1 仍然不成立（5 个）

| 成员 | 真实宿主行为（2026-12-07 复核） | 证据 | 官方期望 |
| --- | --- | --- | --- |
| `simulateKeyboardTap` | 显式 `501`，不注入任何输入；不再返回 `true` | `session_ops.rs` 的 `system/simulateKeyboardTap` 分支 | 模拟键盘按键（d.ts 3789-3794） |
| `simulateMouseMove` | 显式 `501`，不注入输入 | 同上 | 模拟鼠标移动到物理像素坐标（d.ts 3797-3800） |
| `simulateMouseClick` | 显式 `501`，不注入输入 | 同上 | 模拟鼠标左键单击（d.ts 3805-3810） |
| `screenCapture` | 显式 `501`；剪贴板图片回退已移除 | `session_ops.rs` 的 `system/screenCapture` 分支 | 进入截图模式，用户框选区域后返回 Data URL（d.ts 3526-3536） |
| `getNativeId` | 返回稳定的 32 位小写十六进制串（SHA-256 派生），不含主机名或用户名；同一主机稳定 | `session_ops.rs::resolve_native_id` | 哈希后的设备 ID；本宿主的派生自定，未验证与官方值相等（d.ts 3393-3397） |

这 5 项仍未实现官方语义：输入注入与截图依赖**辅助功能 / 屏幕录制权限**；`getNativeId` 已不再泄露主机信息，但派生算法与官方的“按插件独立”未对齐。`simulate*` 与 `screenCapture` 现在以显式 `501` 失败，遵守 `SPEC-015-R6h` 的“不得用貌似合理的值掩盖缺口”。`hideMainWindowTypeString` 原为第 6 项，已于 2026-12-07 撤销剪贴板近似并收敛为结构化 `501`（`SPEC-019-R3`），因此不再计入“已接通但不成立”。测试：`spec_015_r6h_native_id_is_opaque_and_host_answers_replace_the_gaps`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。

### 7.2 本阶段已真实化（10 个）

| 成员 | 原行为 | 现行为 | 实现与测试 |
| --- | --- | --- | --- |
| `getFileIcon` | 恒返回空字符串 | 用 `NSWorkspace.icon(forFile:)` / `icon(forContentType:)` + UTType 渲染真实系统图标，PNG（≤128px）Base64 Data URL；无法解析的输入（空串、不存在的路径）返回空字符串 | `aitools_native::file_icon`（`parse_file_icon_request` / `file_icon_cache_key` / `render_file_icon_png`）+ `session_ops.rs::resolve_file_icon`；`SPEC-015-R6g`；测试 `spec_015_r6g_file_icon_requests_classify_path_extension_and_folder`、`spec_015_r6g_file_icon_cache_key_tracks_path_identity`、`spec_015_r6g_file_icon_host_op_uses_the_cache_and_invalidates_on_change` |
| `getFileIconAsync` | 同上（shim 奇偶成立，但宿主返回空） | 与 `getFileIcon` 同一宿主 op（`SPEC-015-R6d`），现在真正返回图标；宿主失败时 reject 而非静默成功 | `shim.rs` + `spec_015_r6d_async_file_icon_matches_the_sync_icon` |
| `getAllDisplays` | 恒返回单个硬编码显示器（1728×1117，`scaleFactor` 2.0） | 真实 `NSScreen` 枚举：真实 `CGDirectDisplayID`、`bounds` / `workArea`、`scaleFactor`、`label`；非主线程或读不到时返回 500，**不再返回占位值** | `aitools_native::display::list_displays` + `session_ops.rs::exec_display_op`；`SPEC-015-R6f`；测试 `spec_015_r6f_display_selection_and_conversions_are_pure_and_invertible`、`spec_015_r6f_display_ops_never_return_placeholder_metrics` |
| `getPrimaryDisplay` | 同上 | 真实主显示器（DIP 原点处的显示器） | 同上 |
| `getCursorScreenPoint` | 恒返回 `{x: 0, y: 0}` | 真实 `NSEvent.mouseLocation()`，按主屏高度翻转为 DIP | `aitools_native::display::cursor_screen_point`；同上 |
| `getDisplayNearestPoint` | 恒返回同一个硬编码显示器 | 包含该点或距离最近的显示器 | `aitools_native::display::nearest_display`；同上 |
| `screenToDipPoint` | 恒等变换 | 按归属显示器自身原点与 `scaleFactor` 换算 | `screen_to_dip_point`；同上 |
| `dipToScreenPoint` | 恒等变换 | 同上（可逆） | `dip_to_screen_point`；同上 |
| `findInPage` | 宿主无该分支返回 404；shim **吞掉错误并返回 `false`** | 宿主返回 501 并说明"未实现：宿主没有查找能力"；shim 显式抛出，不再返回 `false` | `session_ops.rs` 的 `window/findInPage` 分支 + `shim.rs`；`SPEC-015-R6e`；测试 `spec_015_r6e_find_in_page_host_op_reports_not_implemented`、`spec_015_r6e_find_in_page_fails_explicitly_instead_of_returning_false` |
| `stopFindInPage` | 同上 | 同上 | 同上 |

说明：`findInPage` / `stopFindInPage` 属于"显式失败"而非"真实化"——宿主仍没有页面内查找能力，但它不再把不支持伪装成 `false`。

低严重度语义偏差（逐条定性；2026-12-07 复核）：

| 成员 | 偏差 | 定性 | 当前处理 |
| --- | --- | --- | --- |
| `showNotification` | 丢弃 `clickFeatureCode`，点击通知不会进入功能（官方 d.ts 3325-3331） | **缺陷** | 已修：通知 id 携带 `aitools.clickFeatureCode`，`tap` 点击经 64 条上限的 id 注册表回退后走既有 redirect/launch 路径（`SPEC-015-R6i`）。Tauri action 回调本身无自动断言 |
| `hideMainWindow` | 忽略 `isRestorePreWindow`，隐藏后不把焦点还给之前的系统窗口（官方 d.ts 3175-3180） | **设计限制** | 保留：宿主启动器是常驻窗口，没有"显示主窗口前的应用"可恢复；参数原样转交，不伪造效果。记录于 `SPEC-015-R6i` |
| `shellOpenPath` | 曾返回 `true`；官方返回 `Promise<string>`，成功为空字符串、失败为错误信息（官方 d.ts 3355-3364） | **缺陷** | 已修：宿主返回字符串，shim 原样返回（`SPEC-015-R6i`） |
| `copyText` / `copyFile` | 失败时抛错；官方返回 `boolean`（官方 d.ts 3678-3700） | **缺陷** | 已修：成功 `true`、宿主失败 `false`、`copyFile` 空列表 `false`（`SPEC-015-R6i`） |
| `getAppVersion` | 取 `tauri-plugin-aitools` crate 版本；数值当前恰好一致，但不是应用版本来源 | **缺陷** | 已修：附着宿主时取 `package_info().version`，未附着时才回退 crate 版本（`SPEC-015-R6i`） |
| `isDev` | 取 `cfg!(debug_assertions)`，是构建期而非运行期判断 | **设计** | 保留：本宿主把"开发构建"定义为 dev 语义；release 恒为 `false`，debug 恒为 `true`。返回类型已确认为 boolean（`SPEC-015-R6i`） |

测试：`spec_015_r6i_clipboard_shell_and_dev_answers_use_official_types`（布尔、字符串、版本、`isDev` 类型与 `hideMainWindow` 参数透传）与 `spec_015_r6h_native_id_is_opaque_and_host_answers_replace_the_gaps`（宿主版本、`openPath` 字符串、`screenCapture` / `simulate*` 的 501）。

非缺陷说明：`features/registerMainPush` 只是 `true` 确认（`session_ops.rs` 的 `features/registerMainPush` 分支），真正的 main push 投递走 `main_push.rs` / `main_push_page.rs` / `node_runtime.rs`。探针把 `onMainPush` 映射到这条 op，不代表投递依赖它。

其余 60 个 wired 成员在源码层走真实实现路径（LMDB 存储引擎、剪贴板实现、窗口控制器、文件对话框、AI broker、`defaults` / `osascript` / AX 读取）。本次未逐个做端到端运行时验证，因此不把它们计为"已验收"。

## 8. 本阶段改动与门禁

### 8.1 三个实现批次

| 批次 | 内容 | 条款 | 门禁 |
| --- | --- | --- | --- |
| 1 | 权限门失败关闭（未知 op → 403，v1 只在已知 op 上兼容）；`getWindowType` 按真实调用方 label 返回 `main` / `detach`；`findInPage` / `stopFindInPage` 宿主 501 + shim 显式抛出 | `SPEC-016-R4a`、`SPEC-015-R6e` | `cargo test --workspace` **429 passed / 0 failed / 0 ignored**（55 个 result block）；clippy / fmt / diff-check / rustdoc 全部 exit 0 |
| 2 | 显示器真实化：新增 `aitools_native::display`（`NSScreen` 真实枚举、真实光标、按显示器原点可逆的 DIP↔物理换算），重写 `exec_display_op` | `SPEC-015-R6f` | **431 passed / 0 failed / 0 ignored**；其余同上 |
| 3 | 文件图标真实化：新增 `aitools_native::file_icon`（`NSWorkspace.icon(forFile:)` / `icon(forContentType:)` + UTType，TIFF → PNG ≤128px），宿主 `resolve_file_icon` + `<icon cache>/file-icons/` 缓存（按路径身份键、512 条上限、缓存失败不影响请求） | `SPEC-015-R6g` | **434 passed / 0 failed / 0 ignored**；其余同上 |
| 4 | 权限门收口（未知 `plugin_id` → 403；preload `SessionHostBridge` 全部 `check_permissions: true`）；`simulate*` / `screenCapture` 改为显式 501；`getNativeId` 改为不透明稳定哈希；六项答案语义修正（`getAppVersion`、`shellOpenPath`、`copyText`/`copyFile`、`isDev`、`hideMainWindow`、通知 `clickFeatureCode`）；记录 `.atp` 导入链三处差异 | `SPEC-016-R4a`、`SPEC-015-R6h`、`SPEC-015-R6i`、`SPEC-009-R1a` | 最终门禁数据见 §8.4 |
| 5 | 能力域规划与统一失败契约：25 个宿主能力/系统权限成员按 9 个能力域写成 `SPEC-019`..`SPEC-027`；64 个缺失成员全部注册为结构化失败桩；宿主 501 携带 `name`/`spec`/`reason`；未知 op / 未知 plugin / 未声明权限统一为 `permission_denied` + `SPEC-016-R4a`；`hideMainWindowTypeString` 收敛为 501 | `SPEC-016-R4b`、`SPEC-019`..`SPEC-027`、`SPEC-015-R6h` | 见 §8.5 |

### 8.2 改动范围

- **代码改动**：`crates/aitools-native/src/{display.rs,file_icon.rs,lib.rs}`（新增两个模块）、`crates/aitools-native/Cargo.toml`（新增 `objc2-uniform-type-identifiers`，补 `objc2-app-kit` / `objc2-foundation` 特性）、`crates/tauri-plugin-aitools/src/{session.rs,session_ops.rs,sync_surface_tests.rs,lib.rs}`、`crates/aitools-cli/src/lib.rs`（导入链回归测试）、`crates/aitools-js-bridge/src/shim.rs` 与两个测试文件（`spec_015_ztools_parity.rs`）。
- **文档改动**：本文件；`docs/verification/ztools-compat-matrix.md` §4（探针重跑后的 70 wired / 64 missing、当前 64 个结构化桩与 5 个仍不成立成员）；`docs/specs/SPEC-015-ztools-zero-mod-runtime.md` 新增 R6e / R6f / R6g / R6h / R6i 条款；`docs/specs/SPEC-016-*.md` 新增并收口 R4a、新增 R4b；`docs/specs/SPEC-009-cli-mcp-skills-and-dsh.md` 新增 R1a（`.atp` 导入链差异）；`docs/specs/SPEC-019`..`SPEC-027` 为 9 个能力域决策记录。证据：会话 `verification/batch8/`（对当前 shim 重跑的同一探针）。
- **非破坏性**：无提交或推送、无应用替换或启动、无插件执行或启用、无真实 profile / 数据库 / 已安装插件目录写入；真实系统状态只被**读取**（`NSScreen` / `NSEvent` / `NSWorkspace`），图标缓存只写临时目录。

### 8.3 未验证项（必须与结论一起引用）

- 未在签名应用或真实插件上运行；主线程假设（sync op 在 WebKit scheme 回调内联执行，因此 AppKit 调用安全）来自源码阅读，非运行时观测。
- `getFileIcon` 的宿主渲染路径由原生渲染探针（只读，临时文件已删除）+ 宿主缓存/组合测试共同覆盖，未做端到端 UI 验证。
- 显示器真实值在主线程探针中读到过（内建 Retina 1512×982 / workArea 1512×949 / scale 2；外接 1920×1080 / scale 2；光标 DIP ≈ (1010.90, 561.49)），但这些数字依赖当次硬件与窗口布局，不作为契约。
- 权限门原两处缺口已于 2026-12-07 关闭：未知 `plugin_id` 返回 403；preload `SessionHostBridge` 全部使用 `check_permissions: true`。测试 `spec_016_r4a_unknown_plugins_and_the_preload_bridge_are_fail_closed`。
- 通知点击的目标解析（`clickFeatureCode` → redirect/launch）由宿主 `Notification::on_action` 实现，但没有可自动构造的 Tauri action 回调测试；已验证的是 id 分配、payload 键与 64 条注册表上限的代码路径。
- `.atp` 导入链的差异（无执行位、无空目录、符号链接实体化）由 `spec_009_r1_atp_pack_does_not_preserve_exec_bits_empty_directories_or_links` 覆盖；直接目录导入保留 0755/0644 并拒绝内部符号链接，两条路径未做同一插件上的端到端对比。

### 8.4 第四批门禁（2026-12-07）

`cargo test --workspace --no-fail-fast` **436 passed / 2 failed / 0 ignored**（55 个 result block）。两个失败在 `HEAD` 上、把 js-bridge 改动 stash 后仍可复现，属既有/环境问题：`spec_016_r7_tray_quit_signals_only_the_verified_owner`（`NotOwner` vs `Signalled`）与 `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node`（local-ip 通知断言）。`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all --check`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` 均 exit 0。渲染端 `svelte-check` 0 error / 0 warning、`vite build` exit 0、`node --test tests/*.test.ts` 47/47；`@aitools/sdk` 类型检查 exit 0。为通过 rustc 1.100 的严格 Clippy，另在未改动功能的文件中做了 6 处兼容编辑（两处 `fetch_update` 原子操作改写、三处 SHA 分块、一处排序），行为不变。

### 8.5 第五批门禁（2026-12-07，能力注册表）

`cargo test --workspace --no-fail-fast` **439 passed / 2 failed / 0 ignored**（55 个 result block）。两个失败与第四批相同，均为 `HEAD` 既有问题：`spec_016_r7_tray_quit_signals_only_the_verified_owner`（`NotOwner` vs `Signalled`）与 `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node`（local-ip 通知断言）。`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all --check`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` 均 exit 0。渲染端 `svelte-check` 0 error / 0 warning、`vite build` exit 0、`node --test tests/*.test.ts` 47/47；`@aitools/sdk` 类型检查 exit 0。

说明：首次全量运行时有 8 个 fixture 测试因 `target/` 中遗留自旧 worktree `/private/tmp/aitools-head` 的编译产物而找不到 `plugins/builtin` / `examples` 相对路径；`cargo clean -p tauri-plugin-aitools -p aitools-cli -p aitools-core -p aitools-wasm-host -p aitools-desktop` 后单独复跑全部通过，最终全量数据为上段。该清理只删除构建缓存，不涉及源码或用户数据。

新增回归：
- `sync_surface_tests.rs::spec_016_r4b_unknown_op_and_plugin_share_one_permission_shape`：未知 op / 未知 plugin / 未声明权限的 `name`/`spec`/`reason`/文案。
- `sync_surface_tests.rs::spec_016_r4b_capability_errors_carry_code_spec_and_member`：`screenCapture`、`simulateMouseMove`、`findInPage`、`hideMainWindowTypeString` 的 501 元数据，以及 HTTP 响应体字段。
- `spec_015_ztools_parity.rs::spec_016_r4b_unavailable_members_are_structured_and_complete`：64 个缺失成员全部为可调用函数并抛出 `capability_unavailable`；27 个顶层成员、35 个 `ubrowser.*`、同步/Promise 两个 cloud 成员逐一检查；宿主 501 body 被装饰到 `Error`。

## 9. 建议的后续顺序（按代价从低到高）

已完成（见 §8.1）：

1. ~~`getWindowType()`~~：窗口模型已定为 `main` / `detach` 两类真实窗口，已实现并补测试（`SPEC-015-R6e`）。
2. ~~`getFileIcon` / `getFileIconAsync` 真实化~~：已用 `NSWorkspace` + UTType 实现，R6d 现在真正可用（`SPEC-015-R6g`）。
3. ~~显示器真实化~~：`exec_display_op` 已改真实枚举 / 光标 / 换算，`getDisplayMatching` 与两个 `*Rect` 已随之实现（`SPEC-015-R6f`）。
5. ~~`findInPage` / `stopFindInPage`~~：宿主 501 + shim 显式抛出，不再静默返回 `false`；真正的页面内查找能力仍待补。
6. ~~权限门补齐~~：已失败关闭（`SPEC-016-R4a`）；未知 `plugin_id` 与 preload 通道两处也于 2026-12-07 关闭（§8.3）。

仍待办（按用户指示本阶段只保留方案，不动）：

4. 输入注入与粘贴（**辅助功能权限**）：`simulate*`、`hideMainWindowPaste*` 与 `hideMainWindowTypeString` 一起做，避免半真半假；决策见 `SPEC-019`（本阶段全部结构化 501，`hideMainWindowTypeString` 的剪贴板近似已撤销）。
7. 定时任务 / 全局快捷键 / 插件目录 / 回收站：决策分别见 `SPEC-020` / `SPEC-021` / `SPEC-024` / `SPEC-022`；其中回收站已评估文件系统移动降级并明确拒绝，需原生 `NSFileManager.trashItem` 与用户确认。
8. `ubrowser`：决策见 `SPEC-027`，本阶段明确不做（引擎选型、Cookie 隔离、源策略与下载/上传约束先行）。
9. 屏幕捕获 / 取色 / 捕获源：决策见 `SPEC-023`；媒体 `sharp` / `runFFmpeg`：决策见 `SPEC-026`；自定义窗口与 `sendToParent`：决策见 `SPEC-025`。
10. `findInPage` 的真实宿主能力（WebKit 查找 API 或等效实现），把当前的显式 501 换成真实查找。
11. ~~权限门剩余两处~~：未知 `plugin_id` 已拒绝，preload 通道已纳入同一张 op 表（`SPEC-016-R4a`，2026-12-07）。
