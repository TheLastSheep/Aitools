# zTools 兼容与"无缝切换"矩阵（拒绝 / 降级 / 可用）

2026-12-06，macOS / Apple Silicon，工作区 `aitools`，分支 `codex/fix-launcher-click-hang`。本文件只记录**本阶段实测到的**拒绝、降级与可用边界，用于指导用户"要补什么"，并避免把"不支持"读成"能用"。

边界声明：本阶段的容器 / 迁移部分全部为只读预检 + 安全导入 + 离线迁移演练；另含三个**非破坏性**实现批次（`getWindowType`、文件图标、显示器、显式 `findInPage` 失败、权限门失败关闭），只读真实系统状态（`NSScreen` / `NSEvent` / `NSWorkspace`），图标缓存只写临时目录。全程未提交、未推送、未替换或启动应用、未执行任何插件代码、未写入任何真实 profile / 数据库 / 已安装插件目录。所有夹具为合成数据。

## 1. 容器与导入链路（实测）

| 输入 | 预检 | 导入 | 导入后复核 | 关键差异 |
| --- | --- | --- | --- | --- |
| v1 解包目录 | 支持 | 支持 | — | 复制真实文件系统条目，**不套用归档命名策略**（已知缺口） |
| 配对 ASAR + `.asar.unpacked` | 支持 | 支持 | — | 逐文件 SHA-256 完整性；无签名真实性 |
| `.zpx` | `importable=true` | 成功 | 4 个插件文件与夹具逐字节一致 | 保留可执行位（`preload.js` = 755） |
| `.zip` | `importable=true` | 成功 | 同上 | 同上 |
| `.atp` | `importable=true` | 成功 | 4 个插件文件与夹具逐字节一致 | **不保留可执行位**（644）；目标目录额外含 `ATTOOLS-SIGNATURE.json` |
| `.upx`（大小写不敏感） | `unsupported_upx`，**拒绝** | **拒绝** | 不创建目标、源 hash 不变 | 当前项目尚无经过验证的格式合同 / 合法可复现实例，不是断言外界不存在解析器 |
| `.upxs`（大小写不敏感） | `unsupported_upxs`，**拒绝** | **拒绝** | 不创建目标、源 hash 不变 | [官方 changelog](https://res.u-tools.cn/update_description/5.0.0/index.html) v5.0.0：UPXS 安装包包括加密和开发者签名信息；不猜 ZIP/ASAR，不尝试解密 |

上述两行于 **2026-12-08** 按 SPEC-012-R7a 更新分类与拒绝依据；UPXS 原分类为 `unknown`，一直拒绝。官方依据先由 Context7 历史条目定位，再于 2026-12-09 UTC 直接核实可访问的发布页及[更新日志](https://www.u-tools.cn/changelog/)（[证据](../progress/evidence/2026-12-08-upxs-official-source.txt)）；不是完整二进制格式合同。通用未知输入不再套用 UPX 解释，所有这些拒绝均明确不执行，并给出支持输入替代方案。合成 ZIP/ASAR 改名为 UPX/UPXS 也保持拒绝。见[节点报告与红绿证据](../progress/2026-12-08-02-import-boundaries.md)。其余历史阶段数据不重算。

实测结论（`.zip` / `.zpx` / `.atp` 三条链路）：`inspect-legacy` → `import-legacy` → 再次 `inspect-legacy` 全部成功；源容器 SHA-256 未变；导入产物与合成夹具逐文件一致；三份报告均为 `executed=false`、`registered=false`、`enabled=false`、`requires_rescan=true`。导入**不是**原子发布，成功后仍需显式重扫。

`.atp` 的两处差异是格式限制而非缺陷：其包清单 `ATTOOLS-SIGNATURE.json` 只记录 `path` + `sha256`，没有可执行标志，因此导入统一写 644；签名清单本身被一并复制进目标 v1 目录（复核时按普通文件计 5 个文件、无风险）。若插件依赖可执行位（例如自带原生辅助程序），请改用 `.zip` / `.zpx` / v1 目录导入，或在人工复核后自行 `chmod`。

**2026-12-08 同源 CLI 回归增量（SPEC-012-R7b）：** 同一只读合成 v1 目录直接 import 与真实 `plugin pack` → `.atp` → import 对照：目录目标保留 0755/0644 和空目录；ATP 目标为 0644、无空目录且多一个 `ATTOOLS-SIGNATURE.json`。另一个同源内部 symlink 夹具在目录路径拒绝且不留目标，在 ATP 路径物化为 regular file；源链接、逐文件 hash 和 mode 不变，preload 未执行。两项运行时修改前后均通过，是既有 SPEC-009-R1a / CLI lib 测试的延伸回归，不是新发现或 packer 修改；不替换上面历史 4 文件样本的计数。详见[节点报告](../progress/2026-12-08-02-import-boundaries.md)。

## 2. 仍然拒绝的场景，以及用户需要补什么

预检/导入的拒绝信息现在都追加了 `To proceed: …`（原有措辞保留，可识别）。

| 场景 | 报告中的动作指引 | 是否本阶段可修 |
| --- | --- | --- |
| `.upx` 输入 | `To proceed: supply one of those supported inputs`（v1 目录 / 配对 ASAR / `.zpx` / `.zip` / `.atp`） | 保持拒绝：当前项目未有经过验证的格式合同 / 合法可复现实例，不外推为“没有解析器” |
| `.upxs` 输入 | 同上；明确官方 v5.0.0 changelog 的加密 / 开发者签名依据 | 保持拒绝：不凭扩展名猜 ZIP/ASAR，不解密 |
| 未知格式输入 | 同上；只说明 `unrecognized input format` 和非执行，不再提 UPX | 保持拒绝：须换成明确支持的输入 |
| 目录根没有 `plugin.json` | `To proceed: inspect the directory whose root contains plugin.json, or add a root plugin.json to this directory` | 是（补文件） |
| v1 与 v2 清单同时存在 | `To proceed: keep exactly one manifest at the plugin root` | 是 |
| 缺少入口 | `To proceed: declare \`main\` (or \`development.main\`) or \`preload\` in plugin.json` | 是 |
| 入口字段类型错误 | `To proceed: every entrypoint field (main, preload, logo, icon, features[].icon, development.main, development.preload) must be a relative path string` | 是 |
| 入口为非字符串 | `To proceed: use a relative path string inside the plugin` | 是 |
| 入口逃逸或非本地（含 `:`、`\`、`%`、`?`、`#`、绝对前缀、`..`） | `To proceed: use a relative path inside the plugin without …` | 是 |
| 入口缺失或不是普通文件 | `To proceed: add that file to the plugin or correct the path` | 是 |
| 目标目录已存在 | `To proceed: choose a new destination directory name; existing directories are never overwritten` | 是（换名字） |
| uTools 8.0 官方清单没有 `name` | 明确说明本加载器以 `name` 派生插件 id、官方文档不含 `name`、需先补 `name`、不会自动派生 | 本阶段按用户决定**暂缓**身份策略 |

## 3. 静默降级（不拒绝，但行为与 uTools / zTools 不同）

以下全部以**建议风险**形式出现在预检报告里，不改变 `manifest_loadable` / `importable`，也不产生拒绝：

1. 未识别的根清单键被忽略（列出前 16 个名称 + 总数）。
2. `features[].description` 被丢弃——本加载器读 `explain` 与 `label`；想保留文案请写 `explain`。
3. 未声明 `pluginSetting.single` 时本加载器默认 `false`，uTools 文档为 `true`；显式声明可避免窗口行为差异。
4. `tools[].inputSchema` 缺失或为 null 时本加载器容忍，uTools 要求它存在。
5. 没有根 `logo` 且没有 `features[].icon` 时，回退到插件根的 `logo.svg` / `logo.png` / `icon.svg` / `icon.png`。

其它需要知情的不等价：

- **归档命名策略只作用于归档**：`.zip` / `.zpx` / ASAR 拒绝 `CONIN$` / `CONOUT$`、扩展名前空格、reparse 属性与链接类 extra 字段；v1 目录导入按真实文件系统条目原样复制，不套用该策略。
- **归档成员名只用保守 ASCII 子集**，遇到 Unicode / 大小写歧义时拒绝，而不是改名。
- **`manifest_loadable=true` 不等于运行时兼容**：报告固定声明 `runtime_compatibility_verified=false`、`configuration_migrated=false`、`user_data_migrated=false`。
- **原生 `.node` 附加组件只给人工复核告警**，不会被执行或加载。
- **R9 静态 API 扫描有明确盲区**：只识别 `global.member`、`window.` / `globalThis.` / `self.` 前缀的直接文本访问；解构、别名、计算属性与动态访问**不检测**；不可读 / 超过 `max_api_scan_bytes`（默认 1 MiB）/ 非 UTF-8 的入口报"未扫描"风险，不报错误。
- **哈希不是签名**：`pack_plugin` 把"密钥字节 + 文件摘要列表的 SHA-256"标注为 `ed25519-sha256:`，既不是 ed25519，也无法在本侧验证；预检只校验逐文件 SHA-256 完整性。属既有 `SPEC-009-R1` 实现与文档，本阶段未改打包行为。

## 4. API 面实际可用度（运行时探针，不是静态统计）

方法：官方基线为 `utools-api-types@8.0.0` 的 `utools.api.d.ts`（用 TypeScript compiler API 解析，仅取唯一成员名）；被测对象是 `crates/aitools-js-bridge/src/shim.rs` 的 `TRIPLE_GLOBAL_SHIM_JS`，在隔离 vm 上下文中执行；宿主通道 `__aitools_sync_call__` 换成记录型假实现（返回 null）。不执行任何插件代码，不接触真实宿主、文件系统或网络。Promise 成员先排空微任务再判定。

| 分组 | 成员数 | 已接宿主通道 | 缺失（batch8 探针） | 本地注册器 | 空实现 | 先做参数校验 |
| --- | --- | --- | --- | --- | --- | --- |
| `utools.*` | 91 | 57 | 27 | 4 | 2 | 1 |
| `utools.db.*` | 9 | 5 | 1 | 0 | 0 | 3 |
| `utools.db.promises.*` | 9 | 5 | 1 | 0 | 0 | 3 |
| `utools.dbStorage.*` | 3 | 3 | 0 | 0 | 0 | 0 |
| `utools.ubrowser.*` | 35 | 0 | 35 | 0 | 0 | 0 |
| 合计 | 147 | 70 | 64 | 4 | 2 | 7 |

上表是**三个实现批次之后**重跑探针的结果（证据见会话 `verification/batch8/`，方法与 `batch5` 完全相同，只把 shim 换成当前 `shim.rs`）。批次前为 66 wired / 68 missing；本阶段实现的 4 个成员（`getWindowType`、`getDisplayMatching`、`screenToDipRect`、`dipToScreenRect`）从“缺失”变为“已接宿主通道”。**2026-12-07 的能力注册表批次没有重跑该探针**：64 个 batch8 缺失成员现在在 shim 中全部是结构化失败桩（`capability_unavailable` + `spec` + `member`），因此不再以 `undefined` 出现，但**仍然没有宿主 op，也没有实现官方语义**；“缺失 64”一列保留 batch8 的语义（无宿主通道），不是“现有函数数”。

- 四个全局（`aitools` / `ztools` / `utools` / `rubick`）是同一对象且已冻结；`utools.db` 与 `utools.db.promises` 也已冻结。
- 空实现（真正的桩）：`onDbPull`（函数体为空）、`getUser`（不触达宿主，直接返回 null）。
- 本地注册器（设计如此）：`onPluginReady` / `onPluginEnter` / `onPluginOut` / `onPluginDetach`。
- 先做参数校验（实现存在，无参调用未触达宿主）：`registerTool`、`db.put`、`db.remove`、`db.postAttachment` 及三个 `db.promises.*` 对应成员。
- 缺失的 64 个成员在仓库内**没有对应宿主 op**（全仓检索无匹配），因此保持缺失，不从相邻宿主 op 近似。2026-12-07 起这 64 个成员全部注册为结构化失败桩（`SPEC-016-R4b`）：调用时抛出 `capability_unavailable`，带 `spec`、`member` 与 `nextStep`，但能力本身仍未实现。本阶段补齐的是 4 个缺失成员（`getWindowType`、`getDisplayMatching`、`screenToDipRect`、`dipToScreenRect`）与 10 个"已接通道但不成立"的成员（`getFileIcon` / `getFileIconAsync`、六个显示器成员、两个 `findInPage` 系列）；`getFileIconAsync` 与 `getFileIcon` 走同一 `system/getFileIcon`（**SPEC-015-R6d**：返回 Promise，宿主失败时 reject 而非同步抛出），现在宿主真正返回图标（**SPEC-015-R6g**）。
- 64 个缺失成员的逐项归类（A 可直接实现 / B 需新增宿主能力或系统权限 / C 确认不做）、两个桩的结论与 `ubrowser` 专项评估，见 [`utools-api-gap-classification.md`](./utools-api-gap-classification.md)。该文件同时记录：A 类为 0，但有 **4 个 B 类成员已在本阶段实现**（不需要新系统权限的部分）。
- "已接宿主通道"不等于可用：70 个 wired 成员中仍有 **5** 个在真实宿主中不产生官方语义（三个 `simulate*` 与 `screenCapture` 显式 `501`、`getNativeId` 为不透明哈希但不保证与官方派生一致）。`hideMainWindowTypeString` 原为第 6 项，2026-12-07 已撤销剪贴板近似并收敛为结构化 `501`（`SPEC-019-R3`），不再计入 wired 有效性。批次前的 16 个里有 10 个已真实化（`getFileIcon` / `getFileIconAsync` 由空字符串改为 `NSWorkspace` + UTType 真实图标；六个显示器成员由硬编码/恒等改为 `NSScreen` 真实枚举、真实光标与按显示器原点的可逆换算；`findInPage` / `stopFindInPage` 由"吞掉 404 返回 `false`"改为宿主 501 + shim 显式抛出）。逐条证据见该文件 §7。
- 缺失清单（64）：`onScheduleTrigger`、`createBrowserWindow`、`sendToParent`、`getPluginLocalDataPath`、`getPluginTempPath`、`shellTrashItem`、`captureDisplay`、`screenColorPick`、`desktopCaptureSources`、`hideMainWindowPasteText`、`hideMainWindowPasteFile`、`hideMainWindowPasteImage`、`startDrag`、`requestSchedule`、`getSchedules`、`removeSchedule`、`simulateMouseDoubleClick`、`simulateMouseRightClick`、`redirectHotKeySetting`、`getCmdHotKey`、`getIdleUBrowsers`、`setUBrowserProxy`、`clearUBrowserCache`、`sharp`、`runFFmpeg`、`isPurchasedUser`、`openPurchase`、`db.replicateStateFromCloud`、`db.promises.replicateStateFromCloud`，以及全部 35 个 `utools.ubrowser.*`。

探针局限（必须与结论一起读）：无参调用不等于语义等价；"已接宿主通道"只证明该成员会把请求发往宿主通道，**不证明返回结构与 uTools 一致**；假宿主返回 null，因此本探针不验证任何真实返回值。

## 5. 配置 / 数据迁移链路（实测）

`migration export-ztools` → `init-sandbox` → `preview` → `apply` → `rollback` 全链路在一次性沙箱中通过：

- 导出：适配器 `ztools-single-record-exports`，输入 3 个文件，省略 1 个设置字段，`attachments_supported:false`。
- 预览：新增 1 settings / 1 plugin / 2 documents，冲突 0；预览不写目标。
- 应用：`changed=true`，上一代被保留为备份。
- 回滚：恢复到原 `current_generation`，计数归零。
- 陈旧保护：用过期的 preview 指纹 apply、用过期的 generation rollback，均以退出码 1 拒绝（`stale preview or wrong target` / `stale current generation`）。
- 迁移包与全部源文件 SHA-256 在整条链路前后未变。

明确不迁移：账号、登录态、密钥、宿主安全设置；除 `data.theme` 之外的宿主设置字段（省略并计数，不记录值）；原生附件（缺少字节，拒绝而不是声称已迁移）。

## 6. 硬阻塞与明确不做

- **uTools 8.0 清单身份策略**：按用户决定暂缓（uTools 闭源且加密）。
- **uTools 原生数据导出适配器**：本机未安装 uTools，没有已验证的原始单条导出形状；R8 的 zTools 契约不得当作 uTools 格式。带 `utools` 标签的 R6 逻辑快照已可完整演练。
- **`.upx` / `.upxs` 解析**：仍不实现。UPX 缺少本项目已验证的格式合同 / 合法可复现实例；UPXS 有官方加密与开发者签名说明，但没有据此实现解析或解密。两者拒绝依据与替代输入见 §1 / §2（2026-12-08 更正）。
- **64 个缺失 API 成员**：无宿主 op，保持缺失（其中 4 个已在本阶段实现，见 §4）。
- **签名应用上的性能 / 交互测量**：仍为 BLOCKED，本阶段的 UI 证据全部来自源码契约测试与渲染进程单测，不构成签名包验收。

## 7. 证据位置（会话目录，未入库）

- `verification/batch5/`：`probe-api.mjs`、`shim.js`、`official-members.json`、`utools-api-runtime-probe.{json,md}`（批次前的 API 运行时探针）。
- `verification/batch8/`：`shim.js`（从当前 `shim.rs` 重新提取）、`utools-api-runtime-probe.{json,md}`（三个实现批次之后重跑的同一探针：70 wired / 64 missing）。
- `verification/batch6/`：`build-fixtures.mjs`、`run-import-chain.sh`、`run-migration-chain.sh`、`inspect-*.json`、`import-*.json`、`reinspect-*.json`、`hashes.json`、`migration-*.json`、`migration-chain.json`、`ipc-core-bench.json`，以及本阶段 Rust / 前端门禁日志。
