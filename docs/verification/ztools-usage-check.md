# ZTools 使用体验体检与对齐

2026-12-03，macOS / Apple Silicon。当前签名安装包通过文本、文件、图片的拼音二次筛选，QuickJS 收到完整的原始附件。前序包留有重叠规则的聚合与列表操作、Finder 拖放顺序、系统图片粘贴和原版 OCR 的独立证据。用户使用验收和整体性能仍待覆盖。

本轮按实际使用链路检查两款桌面应用，以 [SPEC-017](../specs/SPEC-017-production-ui-and-builtin-plugins.md) 和本机 ZTools 的实际行为、上游 Vue 实现为依据。历史测试见 [ZTools 平替验收记录](ztools-replacement.md)，不能代替本轮的实机结果。工作区为 `aitools`，开发分支 `codex/fix-launcher-click-hang`；保留前任所有未提交改动。

流程授权：用户于本轮续接时明确「本项目豁免 Claim」，后续实施按该开发分支的普通流程继续；此前因新 Claim 规则而等待确认的限制已解除。此授权不替代规格、独立审查及实际安装包验收。

## 当前基线

- 当前安装执行文件 SHA-256 为 `11bb089d09aff9b51a3a9a5d42ac1bcce3fce195704c52343016e41db44c3363`。于 **2026-12-03 02:01:16 PST** 可回退安装，严格 deep ad-hoc 签名和三种附件的拼音筛选通过。正常用户进程于 **02:02:38 PST** 启动。
- 前一轮重叠规则包的执行文件 SHA-256 为 `a1cda3d47f65586d711ec2c8d339be3731ba73bac95663e5d5f7e695fe7e8aa7`。于 **2026-12-03 01:30:23 PST** 可回退安装，严格 deep ad-hoc 签名和重叠规则的三条系统粘贴链路通过。正常用户进程于 **01:30:32 PST** 启动。
- 前一轮文本标题包的执行文件 SHA-256 为 `d99bb0d3d02cc7ebc007889ea4e1a6d517348172f803ceba24cd33f568cbdebf`。于 **2026-12-02 23:30:38 PST** 可回退安装，严格 deep ad-hoc 签名和两种系统文本粘贴通过。正常用户进程于 **23:30:45 PST** 启动。
- 前一轮文件标题包的执行文件 SHA-256 为 `3341a7a3b7c0221db5148d441f15d2a04c1014213ad52df2331ac0619d0593f9`。于 **2026-12-02 22:29:26 PST** 可回退安装，严格 deep ad-hoc 签名和 Finder 文件复制粘贴通过。正常用户进程在隔离复验后启动。
- 上一轮原版 OCR 验收包的执行文件 SHA-256 为 `2fb5ccbc83796858c299c68e549f3683734bf640198239f61bc782732fc3b304`。于 **2026-12-02 22:08:10 PST** 可回退安装，严格 deep ad-hoc 签名和三类图片的原版 OCR 复验通过。正常用户进程于 **22:08:20 PST** 启动。
- 上一轮图片缩略图包的执行文件 SHA-256 为 `ec40705176214cfd89f130ca7bbe24beb620891090888a2daf2528b5e0439f88`。于 **2026-12-02 21:37:39 PST** 可回退安装，严格 deep ad-hoc 签名及三类图片复验通过。正常用户进程于 **21:37:54 PST** 启动。
- 上一轮文件粘贴对齐包的执行文件 SHA-256 为 `cba9fd6dc8bb132bd89c899df1d11a7308c63cfe43c217ff4455d9ca8061fc5c`。于 **2026-12-02 19:05:30 PST（2026-12-03 03:05:30 UTC）**完成可回退安装。实际安装路径通过严格 deep ad-hoc 签名及真实 Finder 多选拖入复验，随后恢复正常用户进程。
- 上一轮 Finder 名称修复的执行文件 SHA-256 为 `d4672498e83ca13ea24a74d1998b41f697a7793121d641355c1a6a67a982e6da`。于 **2026-12-02 04:56:33 PST（12:56:33 UTC）**可回退安装并通过实际安装路径复验，应用于 **04:57:18 PST（12:57:18 UTC）**正常启动。
- 上一轮三线的安装执行文件 SHA-256 为 `fe9e2fbfe102ab020a9663138f1e53a559afc04eb03eefc23e83e572f06c4952`。于 **2026-12-02 02:27:52 PST（10:27:52 UTC）**安装，严格 deep ad-hoc 签名通过。隔离 profile 复验通过后于 **02:30:54 PST（10:30:54 UTC）**正常启动。安装期间的 profile 快照与备份一致。
- 初始 aitools 安装位置 `/Applications/aitools.app`，执行文件 SHA-256 `553165c3717902562074774516edff1f3bc62440a35fa6ac59b24732f3cd4ef2`。普通 Svelte / WebKit 入口，无 native-preview helpers。
- ZTools 对照来源：已安装桌面应用，以及 `/Users/harris/Desktop/ZTools/src/renderer/src/`。应用设置与插件数据不为本轮对照而修改；只用合成查询和受控测试数据。
- 安装包与此后源代码修复分别记录。源码测试通过不代表安装包已更新，截图也不代表键盘、持久化或延迟验证。

以下按检查完成顺序保留历史结果；中间的待办和失败以相应后续记录为准，不将早期包的结果改记到最终包。

首个统一候选构建到 `target/release/bundle/macos/aitools.app`，执行文件 SHA-256 `478e420b5ede07e0071378fad460fcda812446f2e7343eaa003517ab3591719b`；构建使用 `CARGO_BUILD_JOBS=2 APPLE_SIGNING_IDENTITY=- pnpm tauri build --ci --bundles app --config '{"bundle":{"createUpdaterArtifacts":false}}'`，普通入口，无公证或发布。该次集成检查：renderer Node **27/27**、宿主 lib **94/94**、严格 Clippy 和 diff 检查通过；日志保留于 `/tmp/aitools-usage-build-gJZOrA/`。早先一次 Vite 测试 teardown 打印 build canceled 但退出 0，最终运行未再出现；两次日志均保留。

候选原生验证后，于 **2026-12-02 00:41:56 PST（08:41:56 UTC）** 替换实际安装，安装前后均核对 SHA 和严格签名。旧 app、真实 profile 快照、独立候选 stage 及旧 app 原件均保留于 `~/Library/Application Support/aitools-recovery/usage-parity-RlQGUv/`；profile 备份树比较一致（27 项），安装时未改 profile。替换前无安装态进程。实际 `/Applications` 路径的独立 `installed-settings` 与 `installed-mainpush` 复验均退出 **0**，身份仍为 `478e420…719b`。此后开发中的插件管理/外观改动不在这个冻结候选内。

安装态设置复验核对两组 radio 焦点/checked 切换、light/list 重开保留、恢复 system/aggregate；Escape 后直接输入 x，查询由 `install-radio` 变成 `install-radiox`。初次 native Unicode 驱动立即退出未留足派发时间，未观测到 x；后续 CUA 重做 Escape 后直接输入、无点击/refocus，通过，前次不计应用失败。安装态 mainPush 纯 native 复验 Down 两次选中、完整窗口边界、唯一行真实点击、初始列表及延迟 stream 全部通过。仅操作隔离 profile，自有进程正常退出。

## 使用链路与证据

| 路径 | 预期与依据 | 当前观察 | 状态 / 下一步 |
| --- | --- | --- | --- |
| 唤起 → 输入 | 输入可达，首键不丢，合成输入与物理输入分开 | 安装态严格首个 OS 注入字符无需再次 reopen/refocus，并完成 QuickJS list smoke | 注入首键路径通过；物理首键、IME 未验 |
| 空查询首页 → 搜索结果 | 清晰分组、图标、选中状态与窗口尺寸一致 | 聚合结果截图显示最佳结果与推荐；Right 改变活动项 | 部分观察，补上游实际对照及高度/滚动 |
| 结果 → 插件 → 再次唤起 | 点击可启动，后续仍可操作 | 最终候选合成 HTML 真实点击及同文档复用退出 0；原样 url-to-app 过滤后两次 Esc 返回并直接输入成功 | 本轮路径通过；不代表任意插件及其外部副作用 |
| 键盘导航 / 无障碍 | 可见选项、活动项与可访问节点一致 | 扩展原生核对证实两张 json 卡片已在 AXChildren 中，映射 AXStaticText 且提供 AXPress，选中状态和几何匹配 | 撤销产品节点缺失嫌疑；修正测试驱动的角色/完整名称假设，完整键盘流程仍需继续 |
| 设置入口 / 关闭 | 头像或 `Cmd+,` 打开；Escape 关闭且保留输入上下文 | 新候选 `Cmd+,` 和 Escape 可操作；关闭后不点击或强制 refocus，直接输入 x 进入原查询 | 候选原生焦点路径通过，物理键未验 |
| 设置单选组 | 每组一个 Tab 停靠；方向键切换焦点和选中项 | 最终候选一次连续脚本覆盖 Right/Left、Tab/Shift+Tab、checked/focus、system/aggregate 恢复及 Esc 后直接输入；早期包另验重开保留 | 限定原生路径通过；物理键和 IME 未验 |
| 设置 → 已索引插件管理 | 查询、详情、持久启停、来源诊断及内置锁定一致 | 最终候选真实 IPC 下完成禁用→重启仍禁用→启用恢复、缺源禁用/恢复重扫、坏清单逐项错误、内置按钮锁定 | 候选原生通过；原生 busy/shutdown warning 未触发；不是安装/更新/卸载器 |
| 外观与主题 | 浅深主题正文、辅助文字和高亮可辨认 | 真实 Chromium 144 + 112 状态矩阵通过；最终 WebKit 浅深管理面板视觉样本通过 | 数值结论仅限受控浏览器；原生磨砂对比度和全应用 WCAG 未验 |
| 搜索态 Escape | 先清查询，再清粘贴内容，最后隐藏 | 安装态 Cmd+F 合成 chip + filter query：Esc 清 query 留 chip，直接输入 x，再清 x、chip，最后隐藏 | 原生注入路径通过，已按模式修正旧 SPEC-R2 简写；未改产品行为 |
| 主推送查询与选择 | 回调属于选择时查询，旧操作不能影响新会话；已接受列表继续正常更新 | store 竞态与通道回归已独立复核；安装态新版脚本证明起始选中、单次 Up 到第 20 行、行位于窗口内、真实点击与受控 gate 释放后的 stream | 非实施者定向 13/13、独立反例 3/3；原生环绕/更新通过，内部滚动裁切未自动验证，延迟竞态仍仅 mock IPC |
| 列表插件过滤 / 返回 | 单顶栏输入、结果刷新、Escape 逐层返回 | 最终候选 QuickJS 合成列表和原样 url-to-app empty→AliPan→115→empty、两 Esc 返回及直接输入均通过；上游六文件 hash 不变 | 本轮路径通过；未选择会打开 URL 的结果 |
| 粘贴 / 文件拖入 | chip、过滤与原始载荷一致，输入焦点正确 | Finder 单文件、目录、多选和拖离取消通过；系统文件粘贴替换旧查询；PNG、TIFF、JPEG 在安装路径到达真实 WebKit 插件 | 文件粘贴在同哈希候选完成，安装路径通过多选拖入及三类图片粘贴；物理输入待验 |

## 已确认问题

### 设置单选组不能用方向键切换

在已安装 WebKit 应用中打开设置，Tab 从关闭设置控件进入「跟随系统」单选项。Right 不移动焦点也不改变 checked 值；继续 Tab 依次经过浅色、深色。现有实现使用带 `role="radio"` 的普通按钮，没有原生单选组的键盘操作。修复采用同组 native radio inputs、label 和现有偏好 setter，保持当前布局与视觉状态；独立实机验证必须覆盖方向键、Tab/Shift+Tab、偏好值、Escape 返回。

新候选 `478e420…719b` 首个隔离 run：system 上 Right 选中并聚焦 light，截图变浅；再 Right 选中 dark，截图变深；Tab 直接进入 aggregate，Right 选中 list，Shift+Tab 直接回到 dark。随后 CUA 控制调用发生 MRTR 错误，后续调用挂起约 296.6 秒并重置会话，300 秒控制暂停到时，测试自有进程已结束；这不是应用响应超时或产品失败，也不将该 run 记为完整通过。

第二个隔离 run 正常退出 **0**：system→Right light→Left system；Tab aggregate→Right list；radio 保持焦点时 Escape 关闭，不点击、不调用 refocus，输入 x 后查询从 `radio-preserve` 变成 `radio-preservex`。重新打开保留 system/list，Left 恢复 aggregate、Shift+Tab 返回 system，Escape 保留查询。两个 run 合并覆盖本项范围；成功 profile 最终恢复 system/aggregate，真实用户偏好未改变。本机工具、命令、各 run 的 artifact 身份和日志位于 `/tmp/aitools-unified-native/README.md`。

### 对照工具可用性

CUA 按路径、bundle ID 和显式激活后的 ZTools 绑定均超时。原生托盘操作可显示目标窗口，最后通过精确窗口采集取得了真实首页截图；同查询 `json` 的截图未与新帧同步，仍不能用于结果对照。此前隐藏窗口仍可抓到旧图，不能据此宣称 Escape 或关闭按钮失效。没有触发用户已有进程管理插件的进程控制操作，也未更改 ZTools 设置。本机说明及截图保留于 `/tmp/aitools-usage-audit/`，不入库或公开。

原生 aitools 探针早期只按特定角色和精确 `AXValue=Json` 匹配，不能由计数为零证明结果不存在。随后扩展 Rows、VisibleChildren、Contents、SelectedChildren、FocusedUIElement 并按目标窗口去重，children/all 均为 27 节点；两张 json 卡片原本已经位于 AXChildren，原生角色为 `AXStaticText`、actions 包含 `AXPress`、几何与截图对应，第一张 selected=true。严格值匹配没有命中组合 accessible name，CUA 序列化也省略了卡片。**撤销产品 AX 缺失结论，不为此修改产品。** 本机证据为 `ax-json-children.json`、`ax-json-all.json` 和 `aitools-json-ax-baseline.png`；JSON 仅含角色、动作和几何等诊断信息。独立 headless Chrome 中节点映射 button 的结果保留为另一引擎的观察，不能混同平台角色。

### 主推送异步选择的独立审查

初始真实 store / Vite SSR / mock Tauri IPC 测试证明：A 查询的选择回调等待期间切到 B，旧回调返回 true 会启动旧 group。第一版代次控制解决了此路径，但非实施者的独立反例 `node --test /tmp/aitools-usage-audit/main-push-review.mjs` 仍为 **0 通过 / 2 失败**：IME `setDraftQuery(B)` 未失效旧选择；已经进入启动 IPC 后的迟到 `list_mode` 响应覆盖新查询并切回旧列表。实施者独立复跑确认两项 red，扩展生命周期后两项关闭。

第二次独立复核又发现新回归：进入合法 list mode 会让 entry ticket 失效，复用该 ticket 的推送守卫因此丢弃活跃列表的后续更新。新增反例当时为 **2 通过 / 1 失败**。第三版把 entry 有效性与接受后绑定 session/plugin 的通道分开，作者及非实施复核者均复跑原独立反例为 **3/3**，定向 Node 为 **13/13**，覆盖正常 live push、退出、同插件替换、旧通道冒用新 session ID 和 pending 旧 entry。独立复核认可此边界，可以进入构建与原生验收。已经发往宿主的启动副作用不宣称能撤销；过期 reply 不应再改变当前 UI，过期新列表应精确释放。

合并检查曾在第三项修复前通过 Node **25/25** 和宿主 lib **94/94**，但由于独立反例仍为 red，未据此构建或安装。源码冻结后须重新执行受改动影响的检查，再准备原生包。

冻结后的最终检查与候选身份见上方基线。原生 `candidate-mainpush-auto` 和 `candidate-mainpush-keyboard` 均退出 **0**：单行 fixture 的真实鼠标点击进入 list，先显示 `MP LIST INITIAL`，700 ms 后 `callbackSetList` 追加 `MP LIST STREAM`。键盘轮在无 CUA 激活干扰时 Down 两次，断言目标行 `AXSelected=true`、全部几何位于目标窗口内，再点击并验证流更新。观察轮截图还核对了 group/item 图标与标题/副标题纵向排列；该观察轮受到工具激活导致的 wake/resetSelection 干扰，未完成点击，不计功能通过。原生长列表溢出滚动及延迟竞态未被这两个单行测试覆盖。

后续安装态 `installed-mainpush-long-first-ready` 补验退出 **0**：20 行合成主推送，先等待第 1 行可操作，再从默认首项 ArrowUp 环绕第 20 行。断言末行 `AXSelected=true` 且全部几何位于窗口内，保存目标窗口截图后真实点击，再验证初始列表与延迟 stream。此前误等屏幕外第 20 行 ready 的驱动未发按键，不计产品失败。该轮补足这一长列表环绕/滚动路径，仍不等于任意窗口尺寸或原生延迟竞态验收。

**持久化脚本的独立复核补充：** `main_push_smoke.py` / `main_push_probe.swift` 的首次仓库版本实跑退出 0，但非作者复核发现自动断言不足：发 Up 前只确认首行 ready，没有确认导航首项 selected；行几何只与整个窗口比较，没有验证滚动容器裁剪；两次文本查询可能均在延迟更新后才完成，不能证明 initial 曾单独显示。当前截图可人工确认该样本末行可见，不能替代每轮自动判断。已要求作者补选中起点和受控 stream 屏障，窗口边界与真正内容可见性须明确区分；修订后重跑及复核仍待记录。此为测试证据缺口，不是产品失败。

修订后的仓库脚本通过安装态实跑及非作者定向复核：先记录精确命令卡 `AXSelected=true`，仅发一次 Up 后确认第 20 行 selected；fixture 在文件 gate 为 hold 时只显示 initial，测试确认 initial 存在且 stream 不存在后才 release，再等待 stream。Swift 编译有 60 秒上限。`AXScrollArea` 仅暴露整窗，脚本明确输出 `scroll_container_clip_verified: false`，只检查 `selected_within_window_bounds`；截图可人工观察本次样本，不再宣称自动裁切通过。命令为 `python3 -I tests/native/macos/main_push_smoke.py /Applications/aitools.app --output <本机独立证据目录>`，本次输出 `/tmp/aitools-unified-native/repository-mainpush-gated/`，退出 **0**、身份 `478e420…719b`。非作者检查实际代码、起始 selected、hold 阶段和最终结果文件，并复跑 Python AST 与 Swift warnings-as-errors 编译；未重复 GUI。原始不足和运行记录均保留。

### 搜索返回与首键补验

安装态 `installed-first-key-list` 退出 **0**：唤起后不额外 reopen/refocus，首个 OS 注入字符直接进入输入，随后完成 QuickJS list。另一个隔离 run 用 Cmd+F 附加合成 chip、输入 filter 查询；Escape 先清查询且保留 chip，直接输入 x 成功，再 Escape 清 x、再次清 chip、最后隐藏窗口。该顺序与本机 ZTools 源码一致，已修正 SPEC-R2 的扁平简写。初始探针误按 `AXStaticText` 找 chip，实际为 `AXButton`；更正后通过，不记为产品缺陷。两项均未覆盖物理键、IME、剪贴板或 Finder。

## 三线并行的后续范围

- **搜索、快捷键与插件进出：** 优先实测 query+chip 的 Escape 次序、聚合/列表导航、插件退出焦点、长主推送列表滚动；只有证实与规格/上游一致的缺陷才改行为。原生桌面由一名执行者统一操作。
- **设置与插件管理：** 当前同步是扫描/内存索引，并非完整安装器；先实现已索引插件查看与搜索、重扫逐项错误、外部插件持久启停及统一执行门禁。禁用不删除文件/数据，内置项不可禁用，不修改上游 ZTools 目录；安装、更新和卸载另列未实现。
- **外观、布局与主题：** 先核验半透明背景下的正文与搜索高亮对比、完整主题级联及内容裁切。现有不同查询/不同用户壁纸截图不足以支持像素改版，不擅自替换已定品牌和 19 个前景色 token。

### 外观线：受控主题对比修复

实际 Vite renderer 在受控黑/灰/白背景中复现半透明 shell 的占位/辅助文字和非选中搜索高亮低于 R4 的 4.5:1 要求。修复保留全部 19 个锁定颜色和 shell 透明度，独立 `launcher-contrast.css` 只为相关文字使用现有更安全的 token，选中/悬停仍由各自背景区分。

作者与非实施者分别运行新增回归：Node 数值检查 **1/1**（作者保留修复前 red），Rust trace 单独编译 **1/1**；真实 Chromium renderer 的主题/底色/聚合与列表状态矩阵 **144 项**通过，最低 **4.5856895718:1**。手动主题覆盖相反系统主题的级联亦包含其中。独立审查未发现阻塞；额外 mainPush CSS 级联探针说明标题/副标题颜色规则生效，但不是实际主推送业务验收。作者 Svelte 检查 0 错误/0 警告。浏览器脚本未涵盖全部 metadata/mainPush 业务 fixture；原生 WebKit 磨砂和全部应用文本仍未验。源码已接入，尚未包含在安装的 `478e420…719b` 中。

设置与管理面板的补充主题检查独立发现两处主动错误文字低对比：设置同步失败和插件目录刷新失败在浅色/黑背景为 **4.126:1**。两处改为以既有 danger 和 text-primary token 局部混色，保留全部基础色、背景透明度、布局和交互。作者保留真实 Svelte/mock IPC 的 red，修后及非作者独立复跑均为 **112 项通过**，主动文字最低 **4.8646191174:1**；覆盖系统/手动浅深、黑灰白、同步/目录/逐项扫描错误、后台退出警告和禁用状态语义。inactive 控件保留禁用语义断言，但整体 opacity 尚未按完整控件成组测量，已删除不准确的最小对比数值，不能算作该类文字的精确测量。独立复跑的两次动态 import 缓存失败使目录为空，换用隔离 Vite cache/端口后通过；保留为工具运行记录，不算产品配色失败。原生 WebKit 与完整应用对比仍待验证。

### 管理线：独立复核中的问题

前端首轮 mock IPC 4/4 通过后，非实施者找到了两个实际反例：旧首页请求可在启停刷新完成后返回，重新显示已禁用项；点击插件「详情」会被外层 dropdown 点击处理器抢走焦点，后续输入误改顶栏查询并关闭管理。前者作者独立复现 red 后加入首页代次保护，原反例已 green、仓库真实 store 测试扩至 5/5，等待独立定向复核；后者在实际 Vite/Svelte DOM 中复现，正在修复。宿主拒绝已禁用插件直接启动不等于前端状态已正确；这两项未关闭前不验收管理闭环。

两项 P2 后续已通过非作者定向复核：原首页反例为 green，所有首页响应入口均检查 `latestHome`；额外迟到 pin mutation 用例证明不会应用旧的 disabled 快照，而会重取权威首页且保留已写入 pin。实际组件浏览器回归中，详情保持 `SUMMARY` 焦点，后续输入不关闭管理/不改主查询，管理搜索和 Escape 正常。仓库 mock IPC **5/5**、`plugin-manager-browser.mjs` 与原独立 DOM 反例均通过。宿主 R9 与原生管理流程仍未验；后续已禁用但后台退出失败的 warning 增量另行复核。

后台退出 warning 增量的独立审查又发现：启停已提交、随后目录刷新失败时，面板仍可能显示旧「已启用」和「禁用」按钮。作者复现后增加按插件 ID 的待确认状态、暂停行操作、独立列表错误及重试；非作者重跑现存 Node **5/5**、真实组件 browser 和原失败反例均通过。刷新成功后才恢复已确认状态；后台退出警告与目录读取错误分开，销毁/重开和旧回包亦有隔离。该前端 P2 已关闭，仍不能代替宿主与原生验证。

R9 宿主的独立高风险审查确认 host/capability、独立 settings DB、持久化先于内存发布及 RAII admission 有实现依据，未发现明确的已禁用插件直接启动或管理 IPC 越权绕过；但提出以下未关闭项：来源清单缺失后 mainPush 仍可调用缓存 preload，且不可用插件无法禁用；新增扫描与目录持久化职责应从巨大 `session.rs` 拆出；重扫 IPC 缺少 trace 及跨 blocking span。损坏清单的旧快照、重扫复用缓存的语义也须明确和补验。作者原检查为宿主 **105/105**、桌面 **14/14**、renderer **33/33**、Svelte 0/0 和受影响 Clippy 通过；这些检查没有覆盖上述缺口，不能据此验收。用户豁免 Claim 后已恢复规格更新、反例与修复工作。

上述三项后续通过高风险定向复核：真实 QuickJS 缓存→删除清单→重扫的反例先 red，来源戳和执行前后 hash 守卫修后 green；不可用历史项可安全禁用，恢复并成功扫描前不可启用。扫描职责已移到独立 `plugin_scan.rs`，重扫的 optional trace 在 blocking worker span 传播。坏清单/ID 变化、回调期间删源、相同 size/mtime 伪装、历史项重启恢复及非热更新语义均有对应限定。作者 R9 **16/16**、无热路径内容 hash 检查 **1/1**、宿主 **113/113**、桌面 **14/14**、renderer **33/33**、Svelte 0/0 与严格检查通过；独立审查核对实际代码与日志，未重复全量运行。

复核还确认一个 P2：普通文本、文件和图片搜索直接读取缓存索引，在来源失效但未重扫时仍可显示旧命中，与 catalog/home 不一致。正在补三条搜索路径的统一轻量来源过滤与置信度重算，并明确先释放 index 读锁再访问启停/来源状态，避免反向锁序。相同 size/mtime 的隐蔽变更仍只由执行时 hash 检测，不夸大 UI 实时性；启动/首帧和真实大目录扫描耗时尚未由零 hash 计数证明。原生管理及最终统一包验收继续保持开放。

搜索 P2 已经修复并通过非实施者定向复核：三条实际搜索路径均先物化结果并释放 index 读锁，再按插件 ID 去重做 enabled/来源 metadata 过滤，过滤后重新排序和计算置信度。真实预建索引→删清单且不重扫的三类反例先全部 red，修后删除及损坏场景 green；额外验证剔除最高分后健康插件与系统应用保留、最高置信度下降。失效插件仍在 loaded 记录中，不能绕过未知 ID 处理；低置信度提交判断也使用过滤后的结果。作者宿主 **115/115**、桌面 **14/14**、管理 Node **5/5** 与受影响 Clippy、格式、diff 检查通过；审查者核对实际代码和 red/green 日志，未重复完整测试。当前已无未关闭的代码审查阻塞项，工作区全量检查、核心延迟基准、统一构建及新包原生验收仍待记录。

## 统一检查与包验收进度

全工作区首次检查在 native 的 `spec_010_r1a_records_unbudgeted_wake_phases_without_content` 失败，未捕获 `wake_clipboard_text`。独立诊断证明父环境 `RUST_LOG=warn` 覆盖了测试配置，精确测试在 warn 下 red、unset/trace 下 green；native warn 串行也 31/32，unset 并发/串行均 32/32，排除了单纯并发/flush 推测。sandbox 的五条 `Operation not permitted` 在红绿运行中均存在，来源未归因，不列为这次失败原因。

修复仅将该测试的 TRACE opt-in 前置条件置于同测试程序的精确子进程：父进程不改共享环境或 dispatcher；保留所有原有 span、耗时和内容保密断言，限制子进程时长及输出，并核对实际执行一项测试。运行时代码与生产过滤规则不变。八组环境/并发矩阵全部通过，native 严格 Clippy 通过；非作者核对实际 diff、边界和日志，无阻塞发现。完整工作区随后在原 warn 环境重跑 **退出 0**，包含 native **32/32**、宿主 **115/115**、telemetry **10/10** 及文档测试；原失败日志保留。

全 workspace `cargo clippy --workspace --all-targets -- -D warnings`、Svelte 检查（0 错误/0 警告）、renderer 生产构建、全局格式与 diff 检查通过。renderer 默认并发 Node 测试虽 **33/33** 但出现 Vite WebSocket 端口冲突提示；保留原日志后按 `--test-concurrency=1` 重跑 **33/33**，未再出现端口错误。没有为此终止其他进程或修改产品端口。

核心 `wake_latency` bench 独立运行退出 0：1,200 条 feature search 的 **P50 614µs / P99 2,031µs**；LMDB `get_doc` 输出 P50 0µs / P99 3µs，其中 0 是整数微秒分辨率下的结果，不能称零耗时。该基准不代表原生窗口 wake-to-visible、物理输入、启动扫描或 RSS 验收。日志位于 `/tmp/aitools-final-checks-szYdth/`；随后完成的统一构建及原生验证如下。

最终 workspace 汇总为 **309 passed / 0 failed / 0 ignored**（42 个测试结果块），包含 core parity **5/5**。普通 Svelte 候选已构建完成，时间 **2026-12-02 02:11:24–02:12:58 PST（10:11:24–10:12:58 UTC）**；可执行文件 SHA-256 为 `fe9e2fbfe102ab020a9663138f1e53a559afc04eb03eefc23e83e572f06c4952`，arm64、严格 deep ad-hoc 签名通过。App bundle 为 **13.72 MiB**，不是 installer 大小；未公证或发布。此包完成下述候选验收后已替换安装，安装前包为 `478e420…719b`。

### 最终候选原生验收

同一 `fe9e2f…4952` 候选的 fresh isolated profile 通过真实 catalog IPC → 检索 → 展开详情，原生 `AXDisclosureTriangle` 保持焦点；在详情焦点直接输入 x 不改主查询。点击禁用使按钮转为启用，返回设置并关闭后查询保留，精确可操作插件命中从 **1 变 0**；同 profile 重启仍禁用，启用后命中恢复。移动自有 fixture 来源并重扫后，已启用不可用项仍可禁用，禁用后启用按钮锁定；恢复文件但未扫描时仍锁定，成功重扫后可重新启用。坏清单显示逐项错误，内置 JSON Formatter & Codec 禁用按钮 `AXEnabled=false`。fixture 前后 hash 一致；不修改真实插件或真实 profile。最初详情角色匹配及输入替换驱动失误均保留，不计为产品失败。

浅色和深色主题的 checked 状态与实际管理窗口视觉一致，标题、正文、控件和错误信息层次可辨认；截图仅作原生观察，不证明原生数值对比度。最终同包连续 radio 脚本退出 **0**：system→Right light→Tab aggregate→Right list→Left aggregate→Shift+Tab light→Left system→Escape，未经点击/refocus 直接输入 x，查询成为 `final-checkx`。前一次误用 Command+Shift+Tab 的探针操作导致系统焦点切换，已从验收序列排除；隔离偏好恢复 system/aggregate。

同包 `main_push_smoke.py` 退出 **0**：精确命令卡先 selected，单次 Up 环绕第 20 行，真实点击进入，hold gate 时只有 initial、release 后才出现 stream。自动检查只覆盖窗口边界；`scroll_container_clip_verified=false`，截图人工确认本次样本末行与图标/纵向标题可见。HTML 真实点击和同文档复用、QuickJS enter/filter/select 与唤起首个注入键均退出 **0**。原样上游 `url-to-app` v1.5.0 完成 empty→合成 AliPan→合成 115→empty，首次 Esc 清子输入，第二次返回主搜索，直接 x 将 `openurl` 改为 `openurlx`；未选择或打开 URL。准备、运行前后六个上游文件 SHA 完全一致。完整命令、原生动作、驱动纠正和清理记录位于 `/tmp/aitools-final-acceptance/README.md`；所有自有进程已退出。

**性能观察，不作门槛通过：** 同包在关闭全部插件窗、确认 launcher 隐藏并安静 2 秒后，于 **2026-12-02 02:25:27 PST（10:25:27 UTC）**观测主进程 RSS **100,752 KiB / 98.390625 MiB**。这是操作后的单进程样本，已高于项目 45 MB 预算；未包含 WebKit 子进程，也不是正式长时空闲或进程树测量。不能宣称内存预算通过，未据此推断原因。原生唤醒分位数、物理首键、CJK IME、Finder 拖入、busy/shutdown warning 和更多真实插件仍未验。

### 最终安装与恢复点

候选通过上述限定原生验证后，保留旧安装原件并从已核验 stage 替换 `/Applications/aitools.app`。恢复目录为 `/Users/harris/Library/Application Support/aitools-recovery/final-usage-aJecMF/`，包含旧 app 副本、原件、真实 profile 快照、候选 stage、`RECOVERY.txt` 和 `audit/installation.json`；此前两个恢复点未变。安装前无 aitools 主进程和 profile 打开句柄，安装后 SHA/严格签名正确，真实 profile 内容、路径、类型、模式和符号链接前后与快照相同。首次安装预检因本机 Python 不提供 `os.listxattr` 提前停止，尚未复制或替换；改为内容/模式比较后通过，扩展属性沿用准备阶段检查，没有重测。

实际 `/Applications/aitools.app` 的 fresh isolated mini acceptance 两项均退出 **0**：真实头像点击→管理禁用，原查询保持、精确卡片 **1→0**，启用后 **0→1**；仓库 mainPush smoke 的起始 selected、单次 Up 环绕 20、真实点击、gate 前只有 initial/gate 后 stream 均通过。前台/屏幕窗口守卫曾拒绝未就绪操作，确认自有窗口后重跑通过，未向其他进程发动作。fixture 未变，自有测试进程全部退出，包 SHA 终检不变；未重复候选整套主题/上游/HTML 矩阵。原生摘要、身份和关键结果已从临时目录保存到恢复目录 `audit/final-native/`，截图继续仅留本机。

最终核对工作区仍为 `/Users/harris/Desktop/aitools`、`codex/fix-launcher-click-hang`、HEAD `9049169`；57 项跟踪/新增改动完整保留，新增文件均不超过 500 行，构建结束后没有非文档文件改动。未创建 Git 提交或推送。正常用户启动只核对 `/Applications` 的进程身份及存活，不将其写成真实用户数据的完整交互验收。

## 续接：Finder 文件拖入

沿用 `codex/fix-launcher-click-hang` 和项目 Claim 豁免。上游 `9b15fb1` 的 `SearchBox.vue` 从 `File.name` 取显示名称、与原生路径分开保存；`windowManager.ts` 在外部按住左键时延后失焦隐藏。继续用签名包 `fe9e2f…4952` 和隔离目录核对实际焦点、源文件路径和插件 action。

受控 AppKit `file_drag_smoke.py --check-input-focus` 首轮已发出原生 copy 并看到 chip、命中卡，但 Unicode 注入探针立即退出后没有读到精确查询。保持 sender 存活 200 ms 的同包复跑退出 0，直接输入、筛选、插件精确路径/文件类型均通过。初次失败计为驱动问题。原始结果和修正后证据位于 `/tmp/aitools-drop-parity.hx47ptcp/`。

用实际 renderer 载入 `fileNameForChip` 时，旧实现把 `/tmp/草稿\原件.png` 显示成 `原件.png`。真实 Finder 拖入复现相同问题，QuickJS 收到的 `path`、`name`、`isFile` 和 `isDirectory` 均正确。SPEC-017 R3b 明确 POSIX 文件名的字面反斜杠及 Windows 路径分隔要求后，在共享的 native chip 标签入口修复。8 项粘贴和文件标签回归通过，新增用例确认旧实现失败、新实现通过。

同一旧包另完成原生 Finder 单文件与目录拖入：用独立 Finder 窗口、已核验的源控件和目标搜索框发出系统指针事件，在 launcher 看见标签及匹配，松手后直接输入 `Finder` 过滤命令，再以 Enter 进入 QuickJS，收到精确 `files` 载荷。Finder 列表视图切换仅作用于测试目录。早期列视图未滚到受控文件及图层前置检查未通过的尝试均未发出拖动。通用剪贴板拖入前后代数不变。

Rust 工作区 **309/309**、渲染器 **34/34**、Svelte **0 错误 / 0 警告**。与改动相关的严格 Clippy、格式、diff 检查和 Svelte 生产构建均通过。新标准 Svelte 包为 `d4672498e83ca13ea24a74d1998b41f697a7793121d641355c1a6a67a982e6da`，ARM64、严格 deep ad-hoc 签名通过，bundle 为 **13.72 MiB**。

相同新包的 Finder 名称与目录用例各退出 **0**。`草稿\原件.png` 完整显示，直接输入过滤后插件仍收到原始字段。拖离取消用例同样退出 **0**。目标窗口截图中，60,372 个采样像素有 60,359 个在进入时变暗，并在离开时恢复。放开后 launcher 保持前台，查询为空且无文件标签或清除按钮。早期检查曾误把首页推荐里的同名命令当成文件已附加，最终用例核对了真实 chip 和搜索框。独立 AppKit 双项会话以目录→文件顺序发送，插件逐项验证完整路径、名称和类型，收到的顺序与发送一致。Finder 多选和系统剪贴板复制粘贴仍待验证。

同一签名包跑 `idle_rss_ab.py --gate --owned-group`，两次新 profile 各索引 **135 应用 / 9 插件 / 11 特性**。8 个空闲样本 **97,024–100,448 KiB**，峰值 **102,858,752 B** 高于 **45,000,000 B**，退出 **1**。观测范围为自有 POSIX 进程组和可见后代。OS 管理的 WebKit 服务、交互后峰值与原生唤醒分位数需要单独测量。

新包通过核对后替换 `/Applications/aitools.app`。恢复目录 `/Users/harris/Library/Application Support/aitools-recovery/finder-parity-myluh2i8/` 保留旧包原件、副本、真实 profile 快照与恢复说明，安装前后 profile 路径、类型、模式和内容一致。实际安装路径的 Finder 名称用例和主推送真实点击、受控列表更新均退出 **0**。测试进程退出后正常启动了安装版本。命令和原始日志在 `/tmp/aitools-drop-parity.hx47ptcp/`，关键证据在恢复目录 `audit/`。实现继续保留在 `codex/fix-launcher-click-hang` 对应工作区。

## 续接：原生媒体粘贴

ZTools `9b15fb1` 先识别文件和图片，再由 `SearchBox.vue` 决定是否清空查询。aitools 原先仅在空查询读取部分原生媒体，并对 DOM PNG/JPEG 直接选图片分支。本轮沿用项目 Claim 豁免，按 R3e 先定规格再复现两个差异。

1. 输入框已有查询且有选区时，剪贴板没有 DOM 明文的文件粘贴原先没有触发 typed action。先更新 R3e，再运行 `an opaque Finder selection replaces an active query with ordered file paths`，旧实现断言失败。修改后按原顺序接收文件路径。
2. 同一次粘贴提供 Finder 路径和 DOM PNG 时，旧实现走了图片 action。先补 R3e 优先级，再运行 `a native Finder image file stays a file even with a WebKit image representation`，用例先失败后通过。已有 DOM 图片时仅请求原生文件元数据，拿不到文件路径时仍可使用图片。普通文本编辑、IME 和过期结果丢弃均有回归覆盖。

`launcher-paste-store.test.ts` 使用真实 Svelte store，只替换 Tauri 传输。基线模块保留原查询而失败，当前模块清空原查询，二次过滤后向搜索和启动传相同顺序的路径。`spec_016_r2e_native_paste_preserves_mixed_file_order` 用真实 AppKit 独立剪贴板验证目录和文件字段，以及读取前后代数一致。该测试可与已有单项图片优先级测试交叉核对。

Rust 工作区 **310/310**、渲染器 **38/38**、Svelte **0/0**、严格 workspace Clippy、格式和 diff 检查通过。构建和严格签名校验通过。签名包 `cba9fd6dc8bb132bd89c899df1d11a7308c63cfe43c217ff4455d9ca8061fc5c` 从全新隔离 profile 完成冷启动和索引，测试进程正常清理。候选及关键证据保存在 `target/local-candidates/paste-parity-cba9fd6d/`。

原生 GUI 预检退出 **2**，前台为 macOS 登录窗口。Finder 多选尝试停在匹配或置前测试窗口，未发出受控拖动，不能归为产品失败。正式 Finder 多选、系统通用剪贴板复制粘贴和安装路径复验都等待桌面可用。系统剪贴板有现有条目，测试使用独立剪贴板。当前安装包仍是 `d4672498…e6da`，已恢复正常进程。临时驱动及原始日志见 `/tmp/aitools-paste-parity.36LAN5DE/`。

### 解锁后的原生复验

桌面预检通过后，使用同一签名包及全新隔离 profile。真实 Finder 多选拖入文件和目录，实际 launcher 显示文件标签，松手后直接输入产生二次过滤，QuickJS 收到两条完整路径、名称和文件类型。这个用例观测到插件收到文件→目录。外部读取未得到 Finder 拖拽板的独立顺序样本，严格顺序对照使用下一条复制粘贴路线。

实际 Finder `Cmd+C` 产生了两条可核对的 `public.file-url`。在 launcher 输入 `existing media search` 后发 `Cmd+V`，查询清空并出现文件标签，直接键入 `Finder mixed` 能筛选命令，QuickJS 逐项比对路径、名称和类型。系统剪贴板与插件接收均为目录→文件。测试只在原系统剪贴板为空且代数匹配时复制样本，且只清除仍属于样本的内容。测试结束时剪贴板为空。

首次解锁后，一次 Finder 辅助程序在解析第二个 AX 行时丢失测试窗口，未发选择。修订为在唯一受控目录内按 `Cmd+A`，并从插件与剪贴板两端核对确切的两项。另一早期剪贴板检查误按规范化路径的前缀拒绝测试 URL，修正后验证了本次 Finder 复制且清理了该夹板。独立 AppKit 写入对照的首次运行已显示文件标签并清除查询，插件匹配未通过。后续确认写入工具把 `/private/tmp` 写成了 `/tmp`，与 fixture 要求的原始字面路径不同；复验工具按原路径构造 URL。

通过上述验证后，从原签名候选安装到 `/Applications/aitools.app`。恢复目录 `/Users/harris/Library/Application Support/aitools-recovery/paste-parity-pmjhc031/` 保留上一包的原件、已验签副本、真实 profile 快照和恢复说明。替换前后 profile 内容和模式一致，恢复正常运行前核对执行文件 SHA 完全相同。

安装路径下的系统粘贴复验预检发现剪贴板已有其他内容，在再次复制或写入前退出，保留已有内容。用 fresh isolated profile 从实际 `/Applications` 路径复验 Finder 多选拖放退出 **0**。插件仍收到两个完整路径及类型，松手后可直接输入，系统剪贴板代数未变。正常用户进程随后启动。关键结果与保护检查记录位于恢复目录 `audit/`，候选包真实 Finder 粘贴通过的证据保留原身份。

## 续接：系统图片粘贴

使用正式安装的签名包 `cba9fd6d…fc5c` 与独立测试 profile。PNG-only 和 TIFF-only 两个系统剪贴板样本均在非空查询上通过 `Cmd+V`。查询清空，图片标签和图片命令出现，纯文本命令被过滤。输入不能命中的筛选词后图片仍在，第一次 Escape 仅清筛选。再次筛选并进入真实 WebKit 测试插件，插件收到 `type: img`、来源 `main`，解码尺寸为 16×12，核对四处 RGBA 样本成功。

每次粘贴前把原剪贴板的类型和字节在内存保留，使用独立剪贴板做同样的恢复预检。实测完成后仅在样本仍归测试时恢复，逐字节核对通过。原始日志只记录测试格式和通过状态。TIFF 结果验证系统输入到插件的完整链路，转换层暂未单独归因。

JPEG 通过同样的查询清空、图片筛选、Escape 和插件载荷验证。JPEG 的四处抽样按有损编码容差比较。用真实点击按下「清除图片」后，标签消失，直接输入仍到达搜索框；再次粘贴同一 JPEG 后插件验证通过。JPEG 两次操作均核对了剪贴板恢复。

三类实测共四次剪贴板往返均通过。正式 app 签名及哈希保持 `cba9fd6d…fc5c`，隔离进程退出后恢复正常用户实例。本轮是对现有规格的签名包验收，未发现需要修改运行时代码的问题。插件为本地受控 WebKit 测试 fixture，四处像素验证与真实 OCR 分开。关键动作、结果和驱动归档在 `target/local-candidates/paste-parity-cba9fd6d/evidence/installed-image-paste/`。

## 续接：图片标签缩略图

ZTools 在粘贴图片后于搜索框内显示缩略图。按 SPEC-017-R3c 补齐 aitools 这一行为，沿用图片标签和清除按钮。按原比例绘制当前图片，尺寸超限或解码失败时回退为图标。用完或过期的位图立即释放。

先写规格和浏览器回归。旧版能显示可移除的图片标签，等待缩略图时失败。实现后 Chromium 通过 PNG、JPEG 像素和留白检查、过期解码、宽度及总像素超限跳过解码、清除按钮归还焦点。Rust 工作区 **311/311**、渲染器 **38/38**、Svelte **0 错误 / 0 警告**、严格 Clippy 和格式检查通过。

arm64 签名候选与实际安装路径的执行文件均为 `ec407051…9f88`。两处各通过 PNG-only、TIFF-only 和 JPEG-only 系统粘贴。对启动器窗口在内存中采样，三种格式均命中缩略图的红、绿、蓝、白四个区域。对同一次粘贴进一步筛选并进入真实 WebKit 测试插件，核对了 `type: img`、16×12 图像尺寸和四处颜色。JPEG 还通过点击移除、直接输入和再次粘贴，移除后窗口内的四个区域消失。每次操作均逐字节恢复系统剪贴板。

安装前后核对了 27 项 profile 快照，旧 app 与快照归档在 `~/Library/Application Support/aitools-recovery/clipboard-preview-xc_w0hjx/`。测试及安装证据在 `target/local-candidates/clipboard-preview-ec407051/evidence/`。签名 app bundle 为 **13.72 MiB**。真实 OCR、唤醒延迟、空闲 RSS 和安装器体积仍待验收。

## 续接：图片命令标题与原版 OCR

ZTools 先用匹配指令的 `label` 生成显示名，再筛选图片指令。aitools 的旧包 `ec407051…9f88` 显示普通别名 `OCR`。在隔离配置中，点击旧标题确实能识别系统粘贴的 PNG。SPEC-005-R4b 与 SPEC-017-R3c 补齐图片标题及二次筛选规则。回归先出现实际值 `OCR` 与预期 `OCR 文字识别` 的差异，实现后验证了图片标签顺序、空标签回退、插件与功能标识以及普通查询。Rust 工作区 **312/312**、渲染器 **38/38**、Svelte **0 错误 / 0 警告**、严格 Clippy 和格式检查通过。

按上游 `ZTools-plugins` 提交 `cac5d365343fe094de596378d7afcb660c4af673` 的锁文件构建原版 `ocr-new`。隔离的 WebKit 配置选用插件本地 HTTP 模式，回环适配器使用 Apple Vision，在实际收到的 1000×180 图像上识别。初次驱动复制了带旧来源路径的索引配置，导致插件未加载。后续仅复制 WebKit 测试设置，由各隔离配置重新索引插件。

签名候选与实际安装路径的 `2fb5ccbc…b304` 各通过三种格式。系统 `Cmd+V` 清空原查询，输入完整「OCR 文字识别」后图片标签保留，点击结果卡片自动识别。三次均获 HTTP 200，OCR 窗口精确显示 `NATIVE OCR SAMPLE 7342`。传给引擎的 PNG、JPEG 与对应剪贴板原图逐字节相同，TIFF 输入转成与合成源 PNG 字节一致的 PNG。每次恢复并核对系统剪贴板。实际安装路径从点击到读取结果的单次样本为 PNG **953.864 ms**、TIFF **710.389 ms**、JPEG **875.177 ms**。

安装前后核对了 27 项配置快照，旧 app 与快照保存在 `~/Library/Application Support/aitools-recovery/ocr-label-no5orzr4/`。证据保存在 `target/local-candidates/ocr-label-2fb5ccbc/evidence/`。其他 OCR 引擎、跨平台行为和项目性能门槛仍待验证。

## 文件指令标题与 Finder 粘贴

ZTools 将命中的 `files` 指令标题用于结果。旧版宿主将所有文件命中显示为功能标题。先更新 SPEC-005-R4c 与 SPEC-017-R3b，再通过实际宿主查询复现：PNG 规则声明 `Inspect image file`，查询返回 `File inspector`。修复后，同一个功能按首条匹配规则选标题，覆盖了 PNG、TXT、规则重叠、空标题回退、混合选择和原始路径顺序。Rust **313/313**、渲染器 **38/38**、Svelte **0 错误 / 0 警告**、严格 Clippy 和格式检查通过。

在实际安装的 `3341a7a3…93f9` 中，用 AppKit 文件 URL 和真实 Finder `Cmd+C` 分别触发系统 `Cmd+V`。一项文件与一项目录只命中混合规则。输入完整匹配标题后，文件标签仍在。点击结果，QuickJS 回报两条精确路径、原始文件名及类型。AppKit 样本先收到目录，Finder 样本先收到文件，两次都与源顺序一致，且均逐字节恢复剪贴板。

同一安装包的首次双项 Finder 拖放确认了标题、筛选及两条精确路径、名称和类型。后续增加拖放过程内的源端采样，补齐了顺序证据。

安装过程保留旧 app 与核对一致的 27 项配置快照，回退目录为 `~/Library/Application Support/aitools-recovery/file-label-yzcbn1ia/`。原生验证及安装证据保存在 `target/local-candidates/file-label-3341a7a3/evidence/`。

### Finder 拖放顺序复核

2026-12-02，在已安装的签名包 `3341a7a3…93f9` 上复验三次。每次在指针还位于 Finder 内和悬停到启动器上时各采样一次。两次采样属于同一拖放代次，单项 `public.file-url` 与 Finder 的文件列表顺序一致。

| 拖放样本 | Finder 源顺序 | QuickJS 收到的顺序 |
| --- | --- | --- |
| 从文件行起拖 | 文件 → 目录 | 文件 → 目录 |
| 从目录行起拖 | 文件 → 目录 | 文件 → 目录 |
| 对调文件与目录的名称排序后，从文件行起拖 | 目录 → 文件 | 目录 → 文件 |

三次均可按匹配标题筛选并点击进入插件。插件收到两条精确路径、文件名和类型，系统通用剪贴板代次未改变。重新运行宿主 Rust 库测试 **116/116**，覆盖原生拖放入口、文件动作载荷与文件规则标题契约。证据及探针代码保存在 `target/local-candidates/file-label-3341a7a3/evidence/finder-drag-order/`。隔离测试退出后于 **22:45:03 PST** 恢复正常应用进程。

## 文本标签的指令匹配与原始载荷

本机 ZTools 源码 `9b15fb1a2a9f` 在 `commandDataStore.ts` 的 `searchTextCommands` 中用固定文本匹配 `regex` 和 `over`，在 `SearchResults.vue` 中把原始粘贴文本代入对应动作。aitools 旧安装包 `3341a7a3…93f9` 的系统粘贴显示了功能别名 `Fixture alias`。定向红测还复现了仅命中 `over` 时按 `regex` 启动，以及渲染器缺少固定文本标记。先更新 SPEC-005-R4d、SPEC-016-R2f 和 SPEC-017-R3e，再补齐匹配、二次筛选和宿主动作重验。

定向回归覆盖命中标题、原文、空匹配、分数并列时的声明顺序，以及过期选择拒绝。每个功能沿用现有排序并展示一条命中结果，ZTools 同时展示多条匹配指令的行为仍待对齐。Rust 工作区 **315/315**、渲染器 **39/39**、Svelte **0 错误 / 0 警告**，严格 Clippy、Rust 格式和 diff 检查通过。首个签名候选 `15de821a…a4c` 已通过两种命令的系统粘贴与 QuickJS 原文校验。日志检查发现两个阶段都缺少可持久化事件，补齐后再次复验。

签名候选和实际安装路径的 `d99bb0d3…debf` 各通过两次系统 `Cmd+V`。`regex` 显示 `Inspect clipboard code`，`over` 显示 `Inspect clipboard note`。两次均能用该标题筛选并点击结果，QuickJS 核对 `code`、`from`、动作类型与原文，包括换行和首尾空格。四次复验均逐字节恢复剪贴板。每次都有先搜索、后启动重验的两条 JSONL 记录，使用同一个 `trace_id`，分别标记宿主与测试插件。两条记录仅包含诊断元数据、校验结果和命令类型。

一次复验在写入前被剪贴板格式保护拦截。先在 AppKit 临时剪贴板核对当时的四种格式均能逐字节还原，再重试。签名 app bundle 为 **13.73 MiB**。安装前后 27 项配置快照一致，旧 app 与快照在 `~/Library/Application Support/aitools-recovery/text-paste-ecfm5lc7/`。候选和安装态证据在 `target/local-candidates/text-paste-d99bb0d3/evidence/`。测试使用独立配置和 QuickJS 测试插件，Windows、Linux 和用户使用验收仍待验证。

## 重叠文本规则的展示与选择

在本机 ZTools `9b15fb1a2a9f` 中，`commandDataStore.ts` 保留所有命中的规则。`useSearchResults.ts` 的聚合视图逐条展示正则匹配，推荐区在筛选后按功能保留首条 `over`。附件没有正则命中时，最佳搜索结果也展示各条 `over`。列表按功能合并筛选后的结果，优先保留正则。aitools 按 SPEC-005-R4e、SPEC-016-R2g 和 SPEC-017-R3e 补齐这条路径。

2026-12-03，以一项功能中两条 `regex` 和两条 `over` 的合成插件定向复现。宿主搜索起初只返回首条正则，扩展候选后仍将选中的 `over` 当作 `regex` 启动。旧安装包 `d99bb0d3…debf` 的系统粘贴也只看到首条正则，输入第二条标题后显示无匹配。修复后宿主逐条返回候选，按引用重验实际规则和原文。过期引用、目标不符或文本仅命中其他规则时拒绝启动。聚合、列表、原文和关联标识的渲染器回归均通过。

这轮源码验证共 **317/317** 项 Rust 测试、**39/39** 项渲染器测试。核心差分套件 **5/5**，Svelte **0 错误 / 0 警告**，严格 Clippy、Rust 格式和 diff 检查通过。

签名候选与实际安装路径运行相同的 `a1cda3d4…8aa7`，分别通过以下样本。每次均使用独立配置、系统 `Cmd+V` 和真实 QuickJS 测试插件。

| 样本 | 实机观察 | 启动校验 |
| --- | --- | --- |
| 聚合视图，正则与 `over` 同时命中 | 两条正则并列，推荐区保留同一功能的首条 `over`。以第二条正则的标题筛选并点击 | 第 4 条声明，`regex` |
| 列表视图，正则与 `over` 同时命中 | 筛选前同一功能只显示首条正则。输入 `Save clipboard note` 后按回车 | 第 6 条声明，`over` |
| 聚合视图，仅 `over` 命中 | 最佳搜索结果展示两条 `over`。点击第二条 | 第 6 条声明，`over` |

六次操作都保留了插件载荷的首尾空格和换行，逐字节恢复剪贴板。每次搜索与启动重验的 JSONL 记录共用一个 `trace_id`，包含规则位置和动作类型。列表探针首次把副标题当成额外结果，给测试插件设置明确副标题后，本地重做同一路径通过。签名 app bundle 为 **13.74 MiB**。安装时 27 项配置快照一致，旧 app 与快照在 `~/Library/Application Support/aitools-recovery/text-rules-tqmz5y7h/`。构建、原生与安装证据在 `target/local-candidates/text-rules-a1cda3d4/evidence/`。Windows、Linux 和用户使用验收仍待验证。

## 附件结果的拼音筛选

本机 ZTools `9b15fb1a2a9f` 的 `commandDataStore.ts` 和 `useSearchResults.ts` 在文本、文件及图片的已匹配指令中按标题、全拼和首字母筛选。用本机相同的 `pinyin-pro` 和 Fuse 配置核对，`wenzishibie` 和 `wzsb` 均命中 `OCR 文字识别`，`wdzh` 命中 `文档转换`，`jietushibie` 命中 `截图识别`。旧安装包 `a1cda3d4…8aa7` 通过系统粘贴显示 `OCR 文字识别`，输入 `WZSB` 后无结果。

先更新 SPEC-005-R4f、SPEC-016-R2h 和 SPEC-017-R3e。红测分别复现宿主缺少拼音键、渲染器忽略全拼和首字母。修复复用 Rust 拼音表，在附件命中生成时从显示标题计算。渲染器保留已有文字筛选，再用全拼与首字母在当前候选内筛选。用例核对了大小写、空格、回退标题、固定文本规则和文件路径。Rust 工作区 **318/318**、渲染器 **39/39**、Svelte **0 错误 / 0 警告**、严格 Clippy、Rust 格式和 diff 检查通过。

签名候选和安装路径运行相同的 `11bb089d…3363`。每例使用独立配置和系统 `Cmd+V`，输入拼音后点击命令，由 QuickJS 校验动作与原始载荷。

| 附件 | 实测关键词与结果 | 插件载荷 |
| --- | --- | --- |
| 文本 | `Wen Zi Shi Bie` 和 `OCR WZSB` → `OCR 文字识别` | `regex`，完整原文、换行和首尾空格 |
| 两项文件 | `WDZH` → `文档转换` | `files`，两条路径、文件名和类型，与原始剪贴板顺序一致 |
| PNG | `JIE TU SHI BIE` → `截图识别` | `img`，原始 PNG 字节完全一致 |

七次通过的候选和安装态复验均逐字节恢复剪贴板。文件探针早期用 Python 的 `/private/tmp` 拼路径，复验改用 AppKit 实际写入的 `/tmp` 文件 URL。安装态首次文件测试记录到 QuickJS 启动，未等到可见回执，随后在两个独立配置中完整复验通过。签名 app bundle 为 **13.74 MiB**。安装期间 27 项配置快照一致，旧 app 与快照在 `~/Library/Application Support/aitools-recovery/attachment-pinyin-6bsblhm0/`。证据在 `target/local-candidates/attachment-pinyin-11bb089d/evidence/`。Windows、Linux 和用户使用验收仍待验证。

## Rust 搜索投影与无损导入基础（2026-12-06）

本轮在 `codex/fix-launcher-click-hang` 的既有工作区上继续开发，保留开始时的 84 项修改/未跟踪路径。先定义 SPEC-017-R3i、SPEC-016 的响应边界与 SPEC-012-R5，再实施两个有限切片；没有提交、发布、替换已安装应用或写入真实用户配置/数据库。

普通搜索的聚合分组、列表去重与稳定排序改由 Rust 生成索引投影，经原有搜索响应返回，宿主在可用性过滤与使用记录补充后计算。Svelte 的聚合/列表视图实际消费该结果，沿用最新请求守卫，并在清空、失败、附件模式和查询不一致时丢弃投影。旧响应保留本地回退。DOM、焦点、IME、方向键与附件二次筛选仍在渲染器，不新增逐键 IPC。共享夹具核对两端策略，另测 Unicode 空白、同分稳定性、重复项、源失效、迟到响应、附件隔离和原始启动身份。独立复核未发现该切片的阻塞问题。

新增 `aitools plugin inspect-legacy <source>` 只读 JSON 预检和 `aitools plugin import-legacy <source> --out <new-directory>`。导入只复制单个已解包 v1 插件，保留文件字节与命令标识，不生成 v2、不执行、不注册/启用、不授予权限。合成 ZTools/uTools 别名夹具验证 SHA-256 一致、v1 重载、已有目标保护、越界/符号链接/特殊文件拒绝、失败清理及遍历预算。原有开发者 `plugin migrate` 未改。成功复制不等于完成安装或业务兼容验收，仍需显式重扫；源目录和目标父目录必须保持离线稳定。

本机 `~/.ztools/plugins` 仅做只读预检。报告在共享 10,000 项遍历预算处停止，包含 40 个顶层条目：21 个目录、16 个不支持的 `.asar` 和 3 个未知文件；4 个目录通过静态导入检查。此为不完整结果，不能计算全量兼容率。历史备份中的依赖树消耗了预算；也观察到开发入口 URL 被保守拒绝、原生 `.node` 文件被标记待审查。没有执行或复制真实插件。配置/数据方案已记录于 SPEC-012：先主题白名单映射，再逐插件文档/附件导出导入、冲突预览、备份回滚与数量/哈希校验；不直接复制活跃数据库、账号或会话目录。

最终 Rust 工作区 **335/335**（新增搜索 3 项、导入 14 项），渲染器 **41/41**，Svelte **0 错误 / 0 警告**。全工作区严格 Clippy、`cargo fmt --all --check`、`git diff --check`、渲染器生产构建和 `cargo build -p aitools-desktop` 调试构建通过。完整日志与预检 JSON 位于本次会话工作目录的 `verification/`，包括 `workspace-tests.log`、`workspace-clippy.log`、`renderer-green.log`、`desktop-build.log` 和 `ztools-preflight.json`。主线程已复核实际导入代码和全量测试结果，不仅依赖实现摘要。

本轮尚未进行新签名包的原生 WebKit/物理键盘验收、跨平台验收、真实插件业务/API 全覆盖或活跃配置/数据迁移，也未重测延迟和 RSS；不宣称 Rust 迁移已带来性能提升。`.asar` 与 `.asar.unpacked` 的联合安全处理、`.upx` 支持和 uTools 磁盘格式映射仍待实现/验证。既有 45 MB RSS 门槛没有放宽。

## 第二批：ASAR 联合导入与离线迁移演练（2026-12-06）

本批继续沿用原分支及已有改动，只写项目源码、构建产物与合成验证目录；未提交、推送、替换应用，未运行/自动启用插件，未读取或修改真实配置与用户数据库。上一节 R5 的“不支持 ASAR”和部分真实目录清单是历史结果，不代表本批新能力或新的兼容率。

`plugin inspect-legacy` / `import-legacy` 已联合处理 `.asar` 和相邻 `.asar.unpacked`：直接选择 sidecar 会解析对应 archive，集合不重复计数，孤立 sidecar 拒绝；逐项校验 Pickle/JSON、路径冲突、偏移/长度、SHA-256 及分块、符号链接/特殊文件和双清单。导入仅独占创建新目录，保持文件字节及安全可执行位，失败只清理本次自有输出。官方 `@electron/asar` 4.1.0 生成的独立合成归档进入常驻回归；未执行其中的 preload/native 文件。有效本地 root main 优先时，非活动 development.main URL 改为提示，不放行活动 URL。

新增显式 `migration export/init-sandbox/preview/apply/rollback`，输入为人工审核的版本化逻辑 JSON，而不是活跃 LMDB/LevelDB。主题白名单、插件映射、`__dev` 隔离、文档/附件、重建本地 revision、数量/摘要检查已落地。preview 不打开数据库；apply 绑定预览指纹，保留前代备份并验证新数据库；rollback 验证当前与备份后切换指针、不删 generation。冲突、过期指纹、受管文件篡改、外来文件和锁占用均拒绝。账号/登录态/密钥不属于迁移范围，结构筛查不能替代对自由文本和不透明附件的人工审阅。

独立复核找到两项边界问题并保留红绿证据：主线程黑盒用例复现 `alias/.` 绕过选中目录的 symlink 检查，现先规范化无害 `.` 再 lstat；另一次只读审查发现大写 `AITOOLS.MANIFEST.JSON` 可绕过双清单检查，现按根保留名 ASCII 不区分大小写拒绝，并覆盖三种大小写形式。后者红测确认旧预检错误报告 `importable=true`，修复后回归通过。日志为 `verification/batch2/symlink-suffix-red.log`、`manifest-case-alias-red.log` 和 `manifest-case-alias-green.log`。

操作说明与边界见 SPEC-012，合成输入为 `examples/migration/snapshot.json`。该示例已通过独立 CLI 完整 export → init → preview → apply → rollback，源字节不变、CURRENT 恢复；沙盒与备份保留在会话 `verification/batch2/example-rehearsal/`，结果记录于 `example-roundtrip.json`。

全部修复落盘后的最终 Rust 工作区为 **371 passed / 0 failed / 0 ignored**（49 个结果块），较上一批新增 36 项；其中 R5/R5a **30/30**、R6 **20/20**（含独立 CLI **4/4**）。渲染器本批最终 **41/41**，无失败/取消/跳过；Svelte **0 错误 / 0 警告**，生产构建通过。严格全 workspace Clippy（`--all-targets -- -D warnings`）、全仓格式、diff/新增文件空白检查和 CLI rustdoc warnings-as-errors 全部通过。日志保留于会话 `verification/batch2/` 的 `workspace-tests-final.log`、`workspace-clippy-final.log`、`frontend-final.log`、`format-check-final.log`、`diff-check-final.log`、`rustdoc-final.log`；修复审查问题前的 370 项运行另留 `workspace-tests-before-review.log`，不与最终数字混用。

剩余限制：`.upx`/`.atp`、真实上游数据导出适配器和 live profile/theme 应用仍未实现；ASAR 路径为安全 ASCII 子集，数据键筛查较保守。完整 API/Electron/Node/native-addon 兼容、Windows/Linux 与新安装包原生体验均未验。本批实现和回归验证不等于用户验收，未调整性能或安全门槛，也不宣称性能提升。

## 第三批：zTools 优先的离线格式与数据适配（2026-12-06，验证中）

先核对上游源码再扩展格式：本机 ZTools `9b15fb1` 的本地安装器和市场下载使用 `.zpx` / `.zip`，`zpxArchive.ts` 证实 ZPX 是 Brotli（当前）或 gzip（历史）压缩的 ASAR。`.upx` 在该上游未找到实现依据；`.atp` 是 aitools 自己的 ZIP 打包格式，不能把两者笼统当作“zTools 剩余格式”放行。R7 因此优先处理有证据的 ZPX/ZIP，并保留来源不明格式的明确拒绝。

数据源合同来自上游 `internal.ts:512–542` 的“我的数据 → 单条导出”：直接保存原始文档 JSON，没有全量备份信封；`database.ts:607–636` 的附件分支仅返回元数据，不含字节。R8 使用项目自定义 selection 清单选择这些离线 JSON 文件，插件命名空间与 `_rev` 作为映射/来源保留，dbStorage 的业务 `value` 层不能剥掉；系统设置只选 `data.theme`，其余字段计数排除。未运行上游模块或数据库单例。原生附件导出不能被误称为完整附件迁移。

合成示例位于 `examples/migration/ztools/`，四个 JSON 已完成语法、引用和命名空间一致性检查；不是实际用户数据。操作步骤和预算/安全边界见 SPEC-012-R7/R8。前端本批检查已通过 **41/41**、Svelte **0/0** 和生产构建（`verification/batch3/frontend-final.log`）。R8 已通过 **15/15** 适配器集成测试、**4/4** 主线程独立 CLI 测试与 **17/17** 既有外部迁移测试（`ztools-cli-and-migration-green.log`），适配器/CLI 定向严格 Clippy 和 SDK 类型检查也通过。仓库示例完整 CLI 演练已成功，源 SHA 不变、前代备份不变、回滚恢复 CURRENT，证据为 `ztools-example-roundtrip.json`；这仍只是合成沙盒，不是实际用户迁移。归档实现最终结果、Rust 全量门禁与生产代码独立复核尚待记录；在此之前不开始 uTools 格式/API 评估。首次主线程 CLI 构建遇到尚未完成的并行归档代码，日志留作 `ztools-cli-preimplementation-build.log`，不计作有效行为红测或通过证据。

归档侧独立复核（主线程直接执行，因后台复核代理因资源余额 403 失败）发现三处真实漏检并完成红→绿修复：

- 设备别名漏检：`CON .txt`、`COM1 .txt`、`CONIN$`、`CONOUT$` 在 ZIP 与 ZPX 两侧都被判为 `importable: true`。
- 类型元数据被静默丢弃：ASi Unix 链接 extra field（tag `0x756e`，声明 mode `0o120777`）被接受，独立 `tar -tvf` 将该条目列为普通文件，证实“类型声明被忽略而非被拒绝”。
- 重解析属性漏检：外部属性 `0x400`（reparse point）被接受。

修复内容：`asar.rs::safe_component` 在取首个扩展名前的词干时先去除尾随空格并补入 `CONIN$`/`CONOUT$`；`package_zip.rs::extras` 由“拒绝清单”改为“白名单”，只容忍 `0x000a`/`0x5455`/`0x5855`/`0x7855`/`0x7875` 这类惰性时间戳/UID/GID 元数据，其余 tag 一律拒绝且不应用到目标文件；属性校验新增拒绝 reparse(`0x400`) 与 device(`0x40`)。证据：修复前 `archive-review-probes-before.log`（8 个探针全部 `importable: true`）→ 修复后 `archive-review-probes-after.log`（同样 8 个 fixture、相同 SHA-256，全部 `importable: false` 并给出具体拒绝原因）；新增回归 `spec_012_r7_reserved_device_aliases_across_zip_zpx_asar` 与 `spec_012_r7_zip_rejects_link_extras_reparse_and_device_attributes`，`legacy_ztools_packages` 为 **13/13**。`aborted-red-attempt.log` 是一次被中断的命令残留，只含编译起始行，不作为红测或通过证据。

已知残留缺口：v1 目录导入路径（`legacy_import.rs::walk`）按真实文件系统条目原样复制，未套用与归档相同的便携命名策略，因此 `CON .txt` 之类名称在“已解包目录导入”上仍会被接受。本批刻意不改变该行为，以免拒绝用户现有目录中合法的非 ASCII 名称；如需统一，应作为单独需求评审。

`.atp`（本仓库 `pack_plugin` 自身产物，`SPEC-009-R1`，**不是** zTools 格式）已补齐只读预检与安全导入，同样不执行、不注册、不启用：

- 合同：必须存在唯一根级普通文件 `ATTOOLS-SIGNATURE.json`，其 JSON 成员必须恰好是 `pluginId` / `files[{path,sha256}]` / `signature`（字符串或 null），任何层级的重复成员一律拒绝；声明文件集合必须与归档文件成员完全一致（未声明成员、声明但缺失成员、重复声明路径、非 64 位小写十六进制摘要、摘要不匹配全部拒绝），且 `pluginId` 必须等于 `plugin.json` 推导出的标识；改名为 `.atp` 的普通 ZIP 仍被拒绝。
- 诚实边界：`signature` 原样出现在风险说明里，**不作为真实性证明**。复核中发现 `pack_plugin` 把“密钥字节 + 文件摘要列表的 SHA-256”标注为 `ed25519-sha256:`，既不是 ed25519，也无法在本侧验证，因此预检只校验逐文件 SHA-256 完整性。`README.md:94-95` 也把 `--sign` 描述为“使用 Ed25519 密钥的可复现签名归档”，与实现不符。该标注问题属于既有 `SPEC-009-R1` 实现与文档，本批未改动打包行为，建议后续单独评审（要么改为真实 Ed25519 签名，要么把标签与文档改成如实的“带密钥的 SHA-256 摘要，不是签名”）。
- `.upx` 仍明确拒绝：上游 ZTools `9b15fb1` 中找不到任何实现依据，不猜测容器格式。
- 证据：新增 `spec_012_r7_atp_pack_readonly_preflight_and_safe_import` 与 `spec_012_r7_atp_pack_manifest_must_match_archive_exactly`；红测 `atp-red.log`（把 `.atp` 还原为 `unsupported_atp` 后 2/2 失败）→ 绿测 `atp-green.log`（`legacy_ztools_packages` **15/15**）；真实 CLI 演练 `atp-cli-smoke/`（`plugin pack` → `inspect-legacy` 报 `kind=atp`、`importable=true`、`files=5`、`errors=[]` → `import-legacy` 后 `registered/enabled/executed` 均为 false、`requires_rescan=true`，源 `.atp` 字节未变）。

zTools 阶段最终门禁（最终源码状态）：`cargo test --workspace` **412 通过 / 0 失败 / 0 忽略**（52 个结果块），`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all --check`、`git diff --check`、`RUSTDOCFLAGS="-D warnings" cargo doc -p aitools-cli --no-deps` 全部退出码 0；前端 **41/41**、Svelte **0 错误 0 警告**、生产构建通过。证据：`final3-*.log`。保留两次有信息量的中间运行：`atp-final-workspace-tests.log` 抓到定向测试漏掉的真实回归（既有 R5 测试仍断言 `unsupported_atp`），`final2-clippy.log` 抓到测试改写引入的 `single_element_loop`；两者均已修复并在 `final3-*` 复验。

需要如实记录的一项非本批问题：`spec_015_r8_unmodified_upstream_bookmark_history_search_pushes_fixture_rows`（`crates/tauri-plugin-aitools`）在机器负载极高时失败两次，单独重跑 3/3 通过。已核实该 crate 不依赖 `aitools-cli`、该 crate 内本批无文件改动、上游语料 `~/Desktop/ZTools-plugins` 未变、失败与通过的运行使用同一测试二进制，因此判定为负载敏感的既有偶发失败，不计入本批通过项，也不作为“稳定通过”的证据。

## 完成条件

每项已确认差异均须有明确的上游行为或规格依据、修复前证据、当前开发分支中的完整实现、合适的回归检查及独立复核。原生行为需在实际 WebKit 包复验；对照缺失、测试失败和未验项保持开放。本轮不以单项修复通过替代整体目标，也不修改既有性能和安全门槛。
