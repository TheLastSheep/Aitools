# R3l：审批回包的前端卡隔离

节点日期：2026-12-08（执行跨至 2026-12-09 UTC）。状态：窄合同已实现，行为红绿、renderer 及既有 Chromium mock 流程验证完成；签名原生与用户验收未完成。

## 范围与基线

- 只修改 `packages/renderer-svelte/src/stores/launcher.svelte.ts`、同包 `tests/launcher-agent-hitl.test.ts`、`docs/specs/SPEC-017-production-ui-and-builtin-plugins.md`，新增本记录及 evidence TXT；实施代理不 commit/push，主线程复核后按用户授权分节点提交与正常推送，见[综合记录](2026-12-08-04-final-validation.md)。
- 开始时 HEAD 为 `5c18278`（任务所述 R3j/k 已在历史中）；目标三个文件无存量改动。保留其他线程的 README、SPEC-015、Rust fixture 及归档改动，不编辑索引/路线、App 视觉、权限或配置。
- 已加载 `fex-code-practices`、`code-simplifier`、`ui-skills-root`；UI CLI 只选 `mattpocock/tdd`。根 `/Users/harris/Desktop/aitools/.fex/fex-code-practices.yaml` 复核不存在，采用默认规则；禁止新增 enum/构造参数属性。复用既有 store、IPC、Vite `ssrLoadModule` 和 Tauri mock，不新增库 API，免 Context7。
- 测试边界按任务指定为真实 store 的公开方法和 getters，控制 IPC 回包及 `Date.now`；不是浏览器/物理键盘验收。

## 按时间记录的证据

1. 先写 SPEC-017-R3l，再把现有 resolve mock 改为可控 deferred。首次夹具迭代未等待 IPC 内的异步模块加载，结果 **3 passed / 5 failed**，属于夹具编写错误，不算行为红测。原日志：[harness-attempt](evidence/2026-12-08-hitl-reply-harness-attempt.txt)。修正为到达 mock IPC 时通知等待者，无 sleep/polling。
2. 生产 store 尚未修改时，`node --test tests/launcher-agent-hitl.test.ts` 得到 **5 passed / 3 failed**（exit 1）：旧成功把 `node_failed` 后的 `error` 改回 `streaming`；旧失败把同 node_id 第二张卡的 `waiting_hitl` 改成 `error`；旧 finally 把第二张卡的 resolving 从 true 清成 false。原五个测试断言保留并通过。日志：[red](evidence/2026-12-08-hitl-reply-red.txt)。终态参数循环在首个断言即失败，其他参数组合不冒称已逐项产生 red。

3. 最小 store 修复：捕获 `pendingHitl` 对象身份，try/catch 在写入前验证同卡及 deadline，finally 只清理原卡；新 suspension 重置自身 resolving。再次运行同一命令 **8 passed / 0 failed**（exit 0），日志：[guard-green](evidence/2026-12-08-hitl-reply-guard-green.txt)。终态循环此时完整覆盖 4 种终态 × 2 种决定 × 3 种回包，共 24 组；finally 覆盖成功、false 和 reject 三组。

4. 补充状态层定量断言后，`node --test tests/launcher-agent-hitl.test.ts` **9 passed / 0 failed**（exit 0）：[green](evidence/2026-12-08-hitl-reply-green.txt)。已有五项断言均保留；增加等待实际 IPC 到达后再 settle，避免依赖 microtask 次数或真实时间。
5. `node --test tests/*.test.ts` **56 passed / 0 failed**（exit 0）：[renderer-tests](evidence/2026-12-08-hitl-reply-renderer-tests.txt)。输出含 Vite `The build was canceled`、`WebSocket server error: Port is already in use` 和依赖重优化信息，测试计数全部通过；不将这些诊断藏作无警告运行，不为消噪修改配置或其他测试。
6. `pnpm check && pnpm build` exit 0：Svelte **0 errors / 0 warnings**，生产 build **143 modules** 成功：[check-build](evidence/2026-12-08-hitl-reply-check-build.txt)。以上命令工作目录均为 `/Users/harris/Desktop/aitools/packages/renderer-svelte`。

7. 主线程运行既有 `node packages/renderer-svelte/tests/launcher-agent-hitl-browser.mjs`：首次在启动等待窗口内未观察到 DevTools 端口文件，断言 `headless browser did not start`（[失败日志](evidence/2026-12-08-hitl-browser-initial-failure.txt)）。独立一次性 profile 诊断在 8 秒检查时发现 Chrome 存活且端口文件存在，保留 allocator / CVDisplayLink 系统诊断（[启动日志](evidence/2026-12-08-hitl-browser-launch-diagnostic.txt)）；根因未定，不能称已修复启动稳定性。没有修改 runner、等待预算或业务断言，原样重跑 exit 0，输出 `launcher agent HITL browser audit passed`（[成功日志](evidence/2026-12-08-hitl-browser.txt)）。它验证真实挂载 App + mock Tauri IPC 的初始倒计时、拒绝禁用、失败/跳过文本、保留响应及 Run Again；不包含新 R3l 的浏览器竞态/跳秒/搜索往返/第二卡，也不代替原生 WebKit。

## 状态层定量结果

- 卡在 `Date.now = 1,000` 创建，期限 `121,000 ms`；时钟依次取 `1,000 / 2,000 / 120,000 / 121,000`，剩余秒数精确为 **120 / 119 / 1 / 0**。分别对 approve_once、approve_session、deny 重复验证，到期后及重复调用均为 false，resolve IPC **0 次**。
- Agent → search → Agent 保持严格相同的卡对象与原期限，resolve/submit IPC **0 次**，没有新 run。
- 第一张卡的旧 reject 和第二张同 node_id 卡的模式往返不代替第二确认；resolve IPC 保持 **1 次**，单独显式调用第二卡后才变为 **2 次**，并发重复调用不增加次数。这里只是 click 对应的 store 方法调用，未执行真实 click。
- 新终态矩阵：node_failed/completed/error/expired × approve_once/deny × true/false/reject = **24 组**；第二张已提交卡的 decision/resolving 对旧 true/false/reject 均隔离，共 **3 组**。

## 审查与限制

FEX 与 code-simplifier 按本次 diff 双视角审查：复用已有 card/expiry/clear/IPC，不引入全局 generation 框架、生产公开接口、新库、IPC 字段、enum 或构造参数属性；注释说明异步身份约束和调用例子。guard 在 try/catch 写入前检查身份，先排除旧卡再调用 expireHitl，finally 不触碰新卡；本次无 App/视觉改动。最终夹具 review 补齐 `completed.trace_id` 并明确 mock 返回类型后，重新执行两条 Node 命令仍为 **9/9、56/56**，对应 green 日志保存最终版本。`git diff --check` 通过；六份本任务 TXT 均核对尾部仅一个换行，无多余空行。

仅前端卡代际隔离；DAG 同批完成丢失、pending sibling 失败处理、宿主 broker run_id 绑定、重叠 submitAgentTurn 的旧事件/回包污染仍是未修 release blockers。不宣称视觉秒跳、物理键盘/IME、签名原生点击、宿主取消、跨平台、latency/RSS 或用户验收。全局跨 run 的无关回包仍可能污染 store；本改动不能作为 DAG/宿主阻塞关闭证据。归档引用、路线与局部验证状态由主线程更新，不把窄切片完成等同于整个身份隔离任务完成。
