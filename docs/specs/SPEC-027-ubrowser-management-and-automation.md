# SPEC-027 — uBrowser 管理与自动化能力决策

- **状态：** proposed / 本阶段明确不做（结构化 `501`），2026-12-07
- **关联：** `SPEC-016-R4a`、`SPEC-016-R4b`、`INV-SEC-01`；缺口分类 [`§4.10`](../verification/utools-api-gap-classification.md#410-ubrowser-管理3-个均为-c) 与 [`§6`](../verification/utools-api-gap-classification.md#6-ubrowser-专项评估)
- **范围（3 个管理成员 + 35 个自动化成员）：**
  - 管理：`getIdleUBrowsers`、`setUBrowserProxy`、`clearUBrowserCache`
  - 自动化：`utools.ubrowser.*` 全部 35 个（`run`、`goto`、`userAgent`、`viewport`、`device`、`click`、`dblclick`、`mousedown`、`mouseup`、`hover`、`press`、`focus`、`input`、`value`、`check`、`scroll`、`file`、`drop`、`paste`、`download`、`evaluate`、`css`、`wait`、`when`、`endWhen`、`markdown`、`screenshot`、`pdf`、`cookies`、`setCookies`、`removeCookies`、`clearCookies`、`show`、`hide`、`devTools`）

## 1. 官方语义与能力依赖

`UBrowser` 是链式操作队列，`run(options?)` / `run(windowId)` 才真正执行，返回 `[...results, UBrowserWindowInstance | null]`。需要：

1. 每插件多个受控浏览器实例（当前每插件只有一个窗口且会复用）；
2. CDP 类自动化通道：元素查询、页面内输入合成、JS 求值、CSS 注入、轮询等待、条件队列；
3. 下载管理、截图/PDF、Markdown 抽取、Cookie 存储、devTools、代理配置；
4. 并发上限、超时、内存/CPU 上限、崩溃恢复与随插件退出清理。

宿主目前一项都不具备。

## 2. 为什么不做的理由

1. **安全边界大于功能收益。** 任意源导航是 SSRF 与内网探测面；`evaluate` + `cookies` 组合等于“以用户登录态在任意站点操作”。官方 `UBrowserWindowOptions` 没有 session/partition 隔离项，照抄会共享用户浏览器 profile，既不安全也不兼容，必须偏离。没有独立 spec 与引擎选型前，不能开工。
2. **不是“返回空集合”就能降级。** `getIdleUBrowsers` 返回 `[]` 会与“没有空闲窗口”混淆；`clearUBrowserCache` 没有对应缓存目录；`setUBrowserProxy` 是流量劫持面。空实现属于静默伪造。
3. **链式 API 无法逐个近似。** 35 个成员共享一个操作队列与页面状态，单独实现 `goto` 或 `screenshot` 没有意义；逐项近似会长期产生“部分支持”的假象。
4. **资源与生命周期未设计。** 多浏览器实例的并发、崩溃、清理、内存上限都会直接影响宿主稳定性。
5. **权限门还未有对应能力族。** uBrowser 需要新的 `browser.*` op 族并进入已知 op 表；未知 plugin/op 的失败关闭已由 `SPEC-016-R4a` 覆盖，但新 op 必须显式登记，不能靠 catch-all。

## 3. 若实现的权限模型（前置条件）

- 新增 `browser.control`、`browser.cookies`、`browser.download`、`browser.proxy`、`browser.devtools` 能力族，全部默认关闭。
- 每插件独立 Cookie 罐与下载目录；禁止共享用户浏览器 profile。
- 源策略：拒绝 loopback、link-local、云元数据端点，或使用显式白名单并防 DNS rebinding。
- 下载与上传路径限制在插件数据目录；拒绝覆盖已有文件；限制大小；上传需用户确认。
- 自定义浏览器窗口必须有独立 label 并绑定 `plugin_id`，否则跨插件越权。
- 代理与 devTools 必须用户批准或直接拒绝。

## 4. 本阶段决定

- **SPEC-027-R1（明确不做）：** 3 个管理成员与 35 个自动化成员在本阶段全部不实现、不近似、不返回空集合。`utools.ubrowser` 命名空间在 shim 中存在，但任何成员调用都抛出结构化错误；这是为了给插件一个可诊断的失败，而不是声称已支持。
- **SPEC-027-R2（管理成员失败契约）：** 三个管理成员为结构化失败桩：`name`/`code` = `capability_unavailable`，`spec` = `SPEC-027-R2`，`member` = 成员名，`nextStep` 说明“uBrowser 子系统未立项”。
- **SPEC-027-R3（自动化成员失败契约）：** `utools.ubrowser` 的每个成员（含 `run`）调用时立即抛出 `Error`，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-027-R3`，`member` = `ubrowser.<name>`，`nextStep` 指向本节安全前置条件。不得返回可继续链式调用的假对象，因为那会让插件误以为队列已建立。
- **SPEC-027-R4（未来接口契约）：** 只有独立 spec 完成引擎选型、源策略、Cookie 隔离、下载/上传约束、权限门与调用方绑定后，才允许开始实现；实现必须保持官方链式语义与返回形状，并明确列出与官方不同的安全偏离（尤其是 Cookie 隔离）。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`（64 个缺失成员全部有结构化桩，含 38 个 uBrowser 成员）、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：SSRF/内网探测、DNS rebinding、Cookie 隔离、下载路径穿越、上传外泄、代理与 devTools 授权的安全测试。
