# 2026-12-08 · 节点 1a：托盘退出身份回归

## 结论与范围

已完成源码级回归修复。失败来自复制并重签 `/bin/sleep` 的测试夹具，未发现需要放宽宿主可执行路径校验的证据；生产 `quit_recorded_owner` 和 `owner_executable` 不变。本节点不代表签名桌面包托盘交互验收。

## 根因与处理

原测试在启动后等待 100 ms，`try_wait() == None` 就把子进程当作健康 owner。独立短/长路径探针观察到 `ps` 返回 `(aitools-native-o)`，随后进程以 SIGILL(4) 结束；`ps -ww` 不改变结果。健康 Rust sleeper 对照返回完整路径，规范化后相等，SIGTERM 为15。这排除了本次路径截断和路径别名假设。

改为复制当前已运行的测试二进制，以 exact-test 自重入分支提供受控驻留进程；子进程写出 ready 文件后才验证身份，不用盲等作为就绪证据。清理守卫在正常及 panic 路径都 kill + wait 自建子进程。

保留缺失/非法 PID、不同可执行文件拒绝、可信 owner 得到 SIGTERM(15)、陈旧 PID 拒绝断言，并加强同名不同目录存活、长路径/空格、符号链接启动别名三类覆盖。不接受 basename/前缀身份匹配。

## 验证前后

| 检查 | 修复前 | 修复后 |
| --- | --- | --- |
| `cargo test --offline -p aitools-desktop spec_016_r7_tray_quit_signals_only_the_verified_owner -- --nocapture` | 0通过 / 1失败，NotOwner != Signalled | 1通过 / 0失败；1.07 s |
| `cargo test --offline -p aitools-desktop` | 未在本节点重跑旧版全crate | 14通过 / 0失败；1.06 s 测试时间 |

证据：[原始失败](evidence/2026-12-08-tray-baseline.txt)、[定向通过](evidence/2026-12-08-tray-green.txt)、[桌面全crate](evidence/2026-12-08-desktop-tests.txt)。Cargo 的三个既有 manifest warning（enigo、xcap、workspace.version）保留，未顺带调整依赖配置。

## 遗留与下一步

- 原生签名包 tray Quit 尚未重验；没有启动或终止用户应用，也没有改变系统权限。
- 路径校验与发信号间的既有进程竞态、kill 退出码表示不属于本次夹具根因，未宣称已解决。
- 下一步：完成 QuickJS 镜像修复，再进入离线导入差异与 UI 可量化回归，最后统一跑完整门禁。

对应 [SPEC-016-R7](../specs/SPEC-016-desktop-wiring-and-security.md)，返回[节点索引](README.md)。
