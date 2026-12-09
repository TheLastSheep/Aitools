# 05：有界 stdio 入口与明确协议版本

**What to build:** 外部 Agent 获得明确的协议版本和错误语义；异常、超长或截断消息不会造成无界读取，也不把一次坏请求变成无说明的服务消失。

**Blocked by:** 01：真实纯工具 MCP 闭环。

**Status:** source-verified（节点 9，2026-12-09；节点 10 补外部 Agent 验收清单与锁步用例，2026-12-09；节点 11 复核并修复 `--transport` 失败面，2026-12-09；节点 13 把清单 §7 的复跑命令落成可执行门禁并验证门禁自身，2026-12-09）；优先级 P1，可与 02/03 独立开展。真实子进程回归已跑，第三方 Agent 客户端验收仍 `blocked`（需要安装/配置客户端的用户授权），HTTP/Streamable HTTP 传输未实现（另票），原生验收属任务 07。

- [x] 先基于官方规范确定 2026-07-28 与 2025-11-25 兼容合同，并记录是否复用成熟协议实现；不默默扩充 HTTP 范围。
- [x] 每请求版本、不支持版本、server/discover、旧初始化路径均有固定输入输出的协议测试。
- [x] 在解析前限制消息字节数；覆盖畸形 JSON、重复字段、无效 envelope/id、超长行、截断及 EOF。
- [x] 对可恢复错误返回正确协议错误并处理下一请求；不可恢复错误明确退出并清理资源，stdout 只写协议内容。
- [x] 区分输入文本、结果文本、序列化帧和单帧读取上限，不能把现有 64 KiB 输入限制说成传输防护。
- [x] 真实子进程回归验证不挂起、通知不误回包；保持 01 三工具结果合同不回退。
- [x] `server/discover` 的版本与目录结果接入外部 Agent 验收清单；一请求一回答的锁步形态有可复跑用例，客户端不可达分支标 `source-only`、第三方客户端联调标 `blocked`（节点 10，SPEC-009-R3c）。
- [x] 清单 §7 的"复跑方式"是一条命令而不是四段手工命令链：`bash scripts/aitools-gate.sh` 的 16 个步骤逐步交出读数，绿色必须包含"证明了正数量工作"的断言、依赖预检（包脚本 / 真实二进制 / 声明发现数）与逐命令退出码；`--selftest` 用 19 个场景双向断言，并要求"退出码即断言"的历史实践模型在至少 5 个场景上判错（节点 13，SPEC-009-R8）。
- [x] `--transport` 的失败面在**猜测之前**就可读：非法值由参数解析器拒绝（exit 2、`stdout` 零字节、不进入会话），错误与 `--help` 同时给出值、选项名与 `[possible values: stdio]`，帮助说明 http 属 roadmap；接受/拒绝集合不变，且不因此声称实现了 HTTP（节点 11，SPEC-009-R3d）。

节点 9 收口说明：第 5 项的“总分配上限”只做到**单帧读取分配**（1 MiB 缓冲上限）与序列化帧上限，进程级总分配预算需要宿主侧计量，未在本票实现，记为已知边界。
节点 10 收口说明：清单里的操作指令本身也是被验证对象——初稿写“裸发 `server/discover` 探测版本”是错的，era 判定只看 `params._meta`，裸帧只会得到 `-32601`；已改为带 `_meta` 的探测帧并保留前后对照实录。
节点 13 收口说明：这一票的验收面此前是"把命令抄在文档里"，而节点 10/11/12 的日志证明抄下来的命令会产出假绿（`pnpm … test` 零字节、npm 占位 `tsc`、8/11 的审计 glob、匹配 0 行的 `^# tests`）。四条都在今天的树上原样复现并转成 selftest 场景；门禁第一次全量运行又在自己身上复现了同族故障（循环里只断言最后一条命令的退出码、按整个步骤日志求和），已改为逐命令累积状态与按命令分片取读数。没有新增配置面：`--only` 只能选步骤，不能改期望数字，因为可被 flag 悄悄放宽的门禁不是门禁。
节点 11 收口说明：复核结论是旧提示**不明确**，且问题在拒绝的位置而不是措辞——只改文案会留下退出码 1、帮助学不到集合、以及接受集合被解析器限死后永不可达的运行时分支。现由 `value_parser` 单点强制；同时规格 R3 的 `--transport <stdio|http>` 标题面已改写，消除规格广告实现拒绝的值这一矛盾。刻意没有引入 `Transport` 枚举：只有一个合法值时它把 roadmap 占位提升成 crate 级类型。
证据：[framing red](../../progress/evidence/2026-12-09-09-r3b-framing-red.txt)、[mutation matrix](../../progress/evidence/2026-12-09-09-r3b-mutations.txt)、[green](../../progress/evidence/2026-12-09-09-r3b-green.txt)、[R3c 锁步用例变异矩阵](../../progress/evidence/2026-12-09-10-r3c-mutations.txt)、[R3c 实录与预算实测](../../progress/evidence/2026-12-09-10-r3c-transcripts.txt)、[R3c 全套门禁](../../progress/evidence/2026-12-09-10-r3c-validation.txt)、[R3d 红](../../progress/evidence/2026-12-09-11-r3d-red.txt)、[R3d 绿与命令行实测表面](../../progress/evidence/2026-12-09-11-r3d-green.txt)、[R3d 变异矩阵](../../progress/evidence/2026-12-09-11-r3d-mutations.txt)、[R3d 全套门禁](../../progress/evidence/2026-12-09-11-r3d-validation.txt)、[R8 门禁红](../../progress/evidence/2026-12-09-13-gate-red.txt)、[R8 历史假绿复现](../../progress/evidence/2026-12-09-13-historical-false-greens.txt)、[R8 变异矩阵](../../progress/evidence/2026-12-09-13-gate-mutations.txt)、[R8 绿与终态](../../progress/evidence/2026-12-09-13-gate-green.txt)，节点报告在 [2026-12-09-13-gate-script.md](../../progress/2026-12-09-13-gate-script.md)，清单本体在[外部 Agent MCP 接入验收清单](../../verification/mcp-external-agent-acceptance.md)。
