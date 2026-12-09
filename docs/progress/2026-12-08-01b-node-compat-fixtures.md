# 2026-12-08 · 01b · Node-compat 镜像夹具修复

## 结论与范围

状态：**夹具修复已实现、源码测试已验证；真实六插件及签名应用验收未完成。** 没有新运行时修复。

本节点沿用指定的 2026-12-08 文件名；实际测试时间为 **2026-12-09 05:16 UTC**，见原始日志。环境为 macOS arm64、rustc/cargo 1.100.0。只修改 [测试夹具](../../crates/aitools-js-bridge/tests/spec_015_ztools_parity.rs) 和 [SPEC-015](../specs/SPEC-015-ztools-zero-mod-runtime.md)，新增本报告与指定绿测日志；未操作索引、运行时、真实插件、权限或配置，未执行 commit/push。

## 根因与最小改动

`spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node` 的 `$HOME/.aitools/atools-legacy-source-backup.tar.gz` 在本机不存在，因此使用内嵌的六个合成镜像，不是六个上游插件目录。

- `local-ip` 镜像原来只调用 `copyText` 和定时 `outPlugin`，根本没有 `showNotification`，与原第 1519 行通知断言冲突。补一条复制后、定时退出前的通知调用。
- `markdown` 镜像原来没有注册 `onPluginEnter`，与原第 1544 行注册断言及后续 `handled == true` 要求冲突；这是 local-ip 失败掩盖的下一处夹具缺漏。补一个最小空回调，覆盖生命周期注册和分发，不伪造运行时结果。
- stderr 明确区分 `local upstream backup` 和 `synthetic mirrors`。未改变备份选择策略或提取逻辑，未引入下载、环境开关或额外依赖。
- 所有原断言、25 ms 等待、源码树 SHA-256 前后比较、`PureRustOnly`、不存在的 Node 路径和 `QuickJsNodeCompat` 层级检查原样保留。

先在 SPEC 中标明镜像证据边界并挂报告链接，再改夹具。已读取 AGENTS、Rust 规则、`fex-code-practices` 和 `code-simplifier`；仓库根 `.fex/fex-code-practices.yaml` 不存在，采用默认规则。双视角复核仅限此次 diff：复用已有桥接调用与夹具结构，不新增抽象，不扩大 JS 风格整理；未改断言或语料分支。

## 红 → 绿与实际验证

| 检查 | 结果 | 证据边界 |
| --- | --- | --- |
| 已有 local-ip baseline | 0 通过 / 1 失败 / 12 filtered out | 通知断言失败；本轮读取已有日志，未冒称新跑红测 |
| 本轮 exact 定向测试 | 1 通过 / 0 失败 / 0 忽略 / 12 filtered out | stderr 明确为镜像模式 |
| 本轮整个 parity 测试文件 | 13 通过 / 0 失败 / 0 忽略 / 0 filtered out | 含上述测试，共 13 个不同用例，不是 14 个 |
| 目标文件 rustfmt、目标测试 strict Clippy、`git diff --check` | 均 exit 0 | Cargo 仍输出既有 `enigo`、`xcap`、`workspace.package.version` 三项 manifest 警告；未改配置消除 |

工作目录 `/Users/harris/Desktop/aitools`，实际命令：

```sh
cargo test --locked -p aitools-js-bridge --test spec_015_ztools_parity spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node -- --exact --nocapture
cargo test --locked -p aitools-js-bridge --test spec_015_ztools_parity -- --nocapture
rustfmt --edition 2021 --check /Users/harris/Desktop/aitools/crates/aitools-js-bridge/tests/spec_015_ztools_parity.rs
cargo clippy --locked -p aitools-js-bridge --test spec_015_ztools_parity -- -D warnings
git diff --check
```

红测原文：[2026-12-08-local-ip-baseline.txt](evidence/2026-12-08-local-ip-baseline.txt)。本轮命令、时间、stdout/stderr：[2026-12-08-node-compat-green.txt](evidence/2026-12-08-node-compat-green.txt)。`--locked` 保持现有 Cargo.lock；完整文件包含使用系统 Node 的用例，不能把整文件绿测描述为完全无 Node。

## 已有独立探针与真实语料限制

本轮只读核对 `/tmp/aitools-local-ip-probe.cbq3Bh/probe.rs`、`results.log`、两个原始 preload 和 `upstream-commit.json`，没有重跑或把临时探针加入测试依赖。既有结果：

- 原 local-ip 镜像：exit 101，copy 1、outPlugin 1、通知 0；添加同步通知和延时通知的独立探针均 exit 0、通知 1。支持“漏调用”而非运行时通知/定时器故障的诊断。
- 原 markdown 镜像：exit 101，注册与 handled 均 false；补注册探针 exit 0、两者均 true。
- 官方 `ZToolsCenter/ZTools-plugins@ef4c4d3d0dd2e6d538e5504a36804dbd30611845` 的 local-ip、markdown 原样 preload 独立探针均 exit 0。前者记录通知与退出，后者记录注册与 handled；探针保留 PureRustOnly 和执行前后哈希检查。这是**此前两份 preload 的独立旁证，不是本轮六插件真实验收**。

本轮只读计算的暂存源码 SHA-256：

| 上游文件 | SHA-256 |
| --- | --- |
| `plugins/local-ip/preload.js` | `0eeb462a1dfecb8b0ae66418b7de0292f5c65aaf7aeb60d11325a1992c9f40f7` |
| `plugins/markdown/public/preload.js` | `e5daf85880073978865bd598ceb4cbe1aae2fa94f6eadb7c5234c33c8160930f` |

来源身份见[固定上游提交](https://github.com/ZToolsCenter/ZTools-plugins/commit/ef4c4d3d0dd2e6d538e5504a36804dbd30611845)及上述已有缓存；本轮未重新下载或独立验签。缓存的提交验证信息与源码哈希不等于应用代码签名、发布物来源认证或完整插件验收。临时目录可能清理，本报告保留结论与哈希，正式回归测试不依赖该目录。

## 风险与后续门槛

- 备份分支未在本轮执行；六插件完整真实语料、原生通知 UI、Windows/Linux 均未验收。后续须在语料可用时跑原断言并记录来源，不能用镜像或两份 preload 探针替代。
- 未生成、安装、启动或验证新的签名应用/安装包，未做公证；桥接 recorder 收到通知不等于桌面系统显示通知。既有签名候选不能代表本次源码。
- Debug 冷启动单次样本：定向 **16.09–18.50 ms**，整文件并发 **22.46–30.42 ms**；不是 P50/P99 基准，也不能证明 `< 10 ms` 预算达标。未复测 wake/RSS 或全 workspace 门禁。
- 本节点只消除这两处镜像夹具缺漏；托盘等其它已知失败与发布阻塞不在范围内，不作已修复声明。
