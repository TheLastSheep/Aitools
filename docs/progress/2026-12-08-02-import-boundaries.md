# 2026-12-08-02：离线导入边界

## 结论与范围

**已实现并回归验证，非上游包 / 用户使用验收。** 本节点仅修正 UPXS 分类、UPX/UPXS 拒绝依据及未知格式诊断，补齐同源真实 CLI 目录 / ATP 导入对照。运行时只改 `legacy_import.rs`；packer 和两条导入路径的元数据行为未改，也不是首次发现这些差异：既有 `spec_009_r1_atp_pack_does_not_preserve_exec_bits_empty_directories_or_links` 已记录先例。

环境：2026-12-08，macOS / Apple Silicon；全部新测试使用一次性合成 v1 夹具，真实 CLI 子进程使用临时 HOME/config/data。先读取 AGENTS、Rust 技能并更新 SPEC-012-R7a/R7b 与 SPEC-009-R1a，再加测试、保留红测、确认元数据基线，最后实现。实施代理未 commit/push，未改依赖版本、AGENTS、配置、宿主权限或其他运行时；主线程复核后补齐节点索引并按用户授权原子提交、正常推送，提交清单见[综合记录](2026-12-08-04-final-validation.md)。只读模式仅设置于临时测试夹具，断言结束后恢复以清理。

## 前后数据与证据

| 项目 | 修改前 | 修改后 |
| --- | --- | --- |
| `.upxs` / `.UPXS` / `.UpXs` | `source_kind` / `kind` 为 `unknown`，拒绝 | 两字段为 `unsupported_upxs`，仍拒绝 |
| `.upx` / `.UPX` / `.UpX` | `unsupported_upx`，拒绝；旧解释称无上游 zTools 实现证据 | 分类、拒绝不变；解释限定为本项目当前未有经过验证的格式合同 / 合法可复现实例 |
| 未知 `.bin` | 通用错误错误地带有 UPX 说明 | 格式中立，保留 `unsupported input`、`To proceed: supply one of those supported inputs` |
| 格式回归 R7a | **0 通过 / 3 失败**，两处明确 `unknown != unsupported_upxs` | **3/3 通过**；大小写拒绝、不创建目标、源 SHA-256 不变、明确非执行 |
| 同源元数据 R7b | 未改运行时先测 **2/2 通过** | **2/2 通过**，行为不变 |
| 定向三套 tests | 未作为修改前完整基线运行 | **35/35**（legacy_import 15、legacy_ztools_packages 16、legacy_manifest_advisories 4） |
| CLI 全 tests | 未作为修改前完整基线运行 | **130/130**，0 failed / 0 ignored；包含既有 R1a lib 先例 |

新增五个测试：

- `spec_012_r7a_upx_upxs_case_insensitive_refusal`：真实 CLI 六种扩展名拼写以及集合 entry 分类。
- `spec_012_r7a_unknown_input_diagnostic_is_format_neutral`：未知输入不再误用 UPX 依据。
- `spec_012_r7a_upx_upxs_do_not_sniff_supported_containers`：独立合成 ZIP/ASAR 在原扩展名可预检；改为六种 UPX/UPXS 拼写的 12 个负例仍拒绝，不凭扩展名猜容器、不解密。
- `spec_012_r7b_cli_same_source_directory_and_atp_metadata`：同一个只读 v1 夹具分别目录 import、真实 `plugin pack` → `.atp` → import。
- `spec_012_r7b_cli_same_source_symlink_directory_refusal_and_atp_materialization`：另一同源内部链接夹具分别走两条路径。

### 实证差异（修改前后相同）

| 元数据 / 内容 | 同一个只读源 | 目录 import 目标 | pack → ATP → import 目标 |
| --- | --- | --- | --- |
| 5 个普通文件的内容 | 每步后 SHA-256 map 不变 | 全部与源一致 | 5 个源文件与源一致，另加 1 个清单文件 |
| 带执行意图的 preload | 0555，操作前后不变 | 0755 | 0644（exec 位丢失） |
| 普通文件 | 0444，操作前后不变 | 0644 | 0644 |
| 空目录 `assets/empty` | 存在，源目录 mode 不变 | 保留且为空 | 丢失 |
| `ATTOOLS-SIGNATURE.json` | 不存在 | 不存在 | 普通文件、0644，本次 unsigned `signature=null` |
| 独立链接夹具 `main-link.html -> index.html` | 原链接类型、目标、mode 及内容 hash 不变 | 拒绝；目标不存在 | regular file，0644，内容等于 `index.html` |

每次目录导入、打包、ATP 导入后均断言源 hash/mode；ATP 输入设为 0444，导入前后 hash/mode 不变。绿测元数据用例的 ATP SHA-256 前后均为 `6825c4d81823b3f3a60f179e7e20438c829c42fc7ccb2571558aa6b82bd13ca3`。不同测试运行的 preload 含不同临时 marker 绝对路径，因此不比较两次运行的包 hash，只比较同次输入前后。

preload 携带写外部临时 marker 的文本，但从不加载执行；每步后 marker 不存在。成功导入 JSON 均断言 `executed/registered/enabled/permissions_granted/runtime_compatibility_verified/configuration_migrated/user_data_migrated=false`、`requires_rescan=true`。这些是静态导入边界证据，不是任意副作用的系统调用审计或运行时 API 兼容证明。

## 格式依据与局限

- UPX：拒绝依据限定在**本项目当前缺少已验证格式合同 / 合法可复现实例**，不声称世界上没有解析器，不把 zTools 的 ZPX 实现推定为 uTools 的 UPX。
- UPXS：[官方 v5.0.0 发布说明](https://res.u-tools.cn/update_description/5.0.0/index.html)「安全性」第 2 项明确安装包升级 UPXS，包括加密和开发者签名信息；[官方更新日志](https://www.u-tools.cn/changelog/)同时确认发布日期为 2024-04-01。主线程于 **2026-12-09 05:19 UTC** 直接抓取并交叉核实两页，保留[原文与检索历史](evidence/2026-12-08-upxs-official-source.txt)。此前 Context7 索引给出的旧 `/docs/guide/changelog` 地址已 404，源码提示、断言及规格现改用可访问发布页。该条目只支持拒绝理由，不是可实现的完整二进制格式规范。
- 两者均明确不执行；替代输入为合法取得并经人工复核的 v1 目录、配对 ASAR、ZPX/ZIP 或 aitools ATP。这里不提供改扩展名、解密、破解签名或运行插件的途径。
- **既有限制未修：真实 Ed25519 签名仍未实现。** `pack_plugin --sign` 仍把密钥字节和文件摘要列表的 SHA-256 标成 `ed25519-sha256:`；导入只校验逐文件 SHA-256/声明集合，不认证作者或签名真实性。未扩展 packer 设计。
- 元数据对照为 Unix-only 测试；未进行 Windows、真实上游授权包业务流、GUI/原生宿主、用户数据库或 profile 验收。离线稳定源/目标父目录、非原子发布、成功后显式 rescan 的既有边界不变。后续若要增加解析/签名能力，需另行确认格式合同、合法样本和设计范围。

## 命令与日志

所有 cargo 命令在仓库根运行；日志保存时仅去除行尾空白与 EOF 多余空行，不删除失败或 warning。

| 步骤 | 命令 | 结果 / 证据 |
| --- | --- | --- |
| 红测，运行时修改前 | `cargo test --offline -p aitools-cli --test legacy_import --test legacy_ztools_packages --no-fail-fast spec_012_r7a -- --nocapture` | exit 101；[red.txt](evidence/2026-12-08-import-boundaries-red.txt) |
| 元数据基线，运行时修改前 | `cargo test --offline -p aitools-cli --test legacy_import spec_012_r7b -- --nocapture` | exit 0，2/2；[metadata-baseline.txt](evidence/2026-12-08-import-boundaries-metadata-baseline.txt) |
| 定向绿测 | `cargo test --offline -p aitools-cli --test legacy_import --test legacy_ztools_packages --test legacy_manifest_advisories -- --nocapture` | exit 0，35/35；[green.txt](evidence/2026-12-08-import-boundaries-green.txt) |
| CLI 全 tests | `cargo test --offline -p aitools-cli --all-features --tests` | exit 0，130/130；[cli-all-tests.txt](evidence/2026-12-08-import-boundaries-cli-all-tests.txt) |
| 格式 / lint / 文档 | `cargo fmt --package aitools-cli -- --check`；`cargo clippy --offline -p aitools-cli --all-targets --all-features -- -D warnings`；`RUSTDOCFLAGS="-D warnings" cargo doc --offline -p aitools-cli --no-deps` | 均 exit 0；[quality.txt](evidence/2026-12-08-import-boundaries-quality.txt) |

最终 `git diff --check` 通过；五份新日志及本报告逐行空白 / 单一 EOF 换行检查通过，并从日志汇总复核 0/3、2/0、35/0、130/0 的 passed/failed 数量。Cargo 的既有 workspace manifest 警告仍为三项：未使用依赖 `enigo`、`xcap` 和未使用字段 `workspace.package.version`；不在授权范围内，未改配置。未把 CLI gates 写成 workspace 全量通过。

## 修改文件

- `/Users/harris/Desktop/aitools/crates/aitools-cli/src/legacy_import.rs`
- `/Users/harris/Desktop/aitools/crates/aitools-cli/tests/legacy_import.rs`
- `/Users/harris/Desktop/aitools/crates/aitools-cli/tests/legacy_ztools_packages.rs`
- `/Users/harris/Desktop/aitools/docs/specs/SPEC-012-three-tier-ecosystem-sdk-and-migration.md`
- `/Users/harris/Desktop/aitools/docs/specs/SPEC-009-cli-mcp-skills-and-dsh.md`
- `/Users/harris/Desktop/aitools/docs/verification/ztools-compat-matrix.md`
- 本报告 `/Users/harris/Desktop/aitools/docs/progress/2026-12-08-02-import-boundaries.md` 及上表五份 `/Users/harris/Desktop/aitools/docs/progress/evidence/2026-12-08-import-boundaries-*.txt` 日志。

SPEC-012 原“没有 UPX 证据”的绝对表述已收窄；矩阵仅更正格式拒绝依据并追加日期明确的同源回归，不重写历史阶段计数或结论。仓库原有及并行任务的其他工作区变更未纳入本节点。主线程复核后仅替换失效的官方引用及其精确断言；随后最终源码上的 workspace fmt、严格 Clippy / rustdoc 与全工作区测试均通过，详见[综合验证](2026-12-08-04-final-validation.md)。
