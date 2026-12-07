# SPEC-026 — 媒体处理（`sharp` / `runFFmpeg`）能力决策

- **状态：** proposed / 本阶段不实现（结构化 `501`），2026-12-07
- **关联：** `SPEC-016-R4a`、`SPEC-016-R4b`、`SPEC-016-R6`；缺口分类 [`§4.8`](../verification/utools-api-gap-classification.md#48-媒体处理2-个b建议不做)
- **范围（2 个）：** `sharp`、`runFFmpeg`

## 1. 能力依赖

| 成员 | 官方语义 | 需要的宿主能力 |
| --- | --- | --- |
| `sharp(input?, options?)` | 创建可链式调用的图像处理实例 | 完整图像处理管线（解码、缩放、裁剪、合成、格式转换、动图、拼接） |
| `runFFmpeg(args, onProgress? / options?)` | 执行 FFmpeg 命令，返回带 `kill()` / `quit()` 的进程句柄 | 内置 ffmpeg 二进制、进程管理、进度流、路径与参数约束 |

`aitools-native` 目前只有应用图标缩放（`render_app_icon_png_128`），不具备通用图像管线或 ffmpeg 二进制。宿主侧 AI 工具有 `os.shell.run`，但只服务宿主 AI 规划器；插件侧 `ai/chat` 不带工具执行，不能复用为 `runFFmpeg` 通道。

## 2. 权限模型（若实现）

- `sharp` 需要 `media.image` 能力；输入/输出路径必须限制在插件数据目录或用户显式选择的文件。
- `runFFmpeg` 需要 `media.ffmpeg` 能力，且必须：
  - 使用宿主内置、固定版本的二进制，不接受插件提供的可执行文件；
  - 参数白名单/黑名单，禁止任意协议、任意路径、覆盖已有文件、网络输出；
  - 限制并发、CPU/内存与运行时长，提供可靠终止；
  - 进度只回传结构化数值，不泄露文件内容。
- 未声明权限返回 `403`；宿主未实现返回结构化 `501`。

## 3. 风险

1. **`runFFmpeg` 等于插件可控的任意进程参数：** 可读写任意路径、覆盖文件、长时间占用资源；在没有沙箱与路径约束前属高危能力。
2. **`sharp` 兼容面巨大：** 链式算子数十个，逐个近似会长期产生“部分支持”的假象，并带来解码漏洞与内存放大。
3. **资源耗尽：** 大图/大视频可耗尽内存或磁盘；需要硬上限。
4. **路径外泄：** 输出路径可被用来覆盖用户文件或写入敏感目录。

## 4. 本阶段决定

- **SPEC-026-R1（不实现）：** 两个成员本阶段不实现。不得用系统 `sips`、`os.shell.run`、图标缩放或空对象近似。
- **SPEC-026-R2（失败契约）：** shim 安装结构化失败桩，`name`/`code` = `capability_unavailable`，`spec` = `SPEC-026-R2`，`member` = 成员名，`nextStep` 说明 `sharp` 需图像管线、`runFFmpeg` 需受控内置二进制。
- **SPEC-026-R3（未来接口契约）：** 实现时 `sharp` 只暴露官方声明且真实支持的算子，并在文档中列出不支持项；`runFFmpeg` 返回官方进程句柄，`kill()`/`quit()` 必须真实终止进程，退出码与 stderr 按官方形状返回。任何“只返回成功但未处理”的实现都不满足本条款。

## 5. 验证

- 本阶段：`spec_016_r4b_unavailable_members_are_structured_and_complete`、`spec_016_r4b_capability_errors_carry_code_spec_and_member`。
- 未来：参数注入、路径穿越、超时终止、并发与内存上限的安全测试。
