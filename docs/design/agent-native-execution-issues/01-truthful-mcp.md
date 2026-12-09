# 01：真实纯工具 MCP 闭环

**What to build:** 外部调用方可以列出并实际执行 JSON 格式化、Base64 编码和解码；未实现工具不会假报成功，客户端自报批准不产生权限。

**Blocked by:** None (can start immediately).

**Status:** source-verified（2026-12-08），不是外部客户端或上线验收。

- [x] 先写 SPEC-009-R3a，5 个新增行为测试在旧 runtime 全部失败、修复后全部通过。
- [x] 协议目录只列真实工具，不使用 Top-K 截断；正常输出同时包含文本和结构化结果。
- [x] Tier-1/Tier-2 的客户端 approved 标记无效；宿主允许但未接 executor 的工具仍失败关闭。
- [x] 验证 Unicode、空输入、非法 JSON/Base64、字段类型、额外字段、输入/输出上限。
- [x] 真实 CLI 进程完成 initialize/list/call，通知不响应，工具错误后可继续处理正常调用。
- [x] CLI + toolkit 143 项测试、strict CLI Clippy、CLI rustdoc 通过。

边界：不执行文件、剪贴板、网络和系统命令，不宣称传输帧有界或完整 MCP 2026 兼容；真实外部客户端在 07 验收。
