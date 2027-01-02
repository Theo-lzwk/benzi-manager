# Gemini 项目入口

在仓库内开发或复审时与 Codex 共用 [AGENTS.md](AGENTS.md)，先读该文件并按其中的 S001 分节要求执行。同一任务的模型、角色和可写范围以用户指派为准。不要自动调用其他模型或 Codex 专用调度器。

- 总工经 `agy` 指派第三方评估时，仅据所给脱敏材料独立回答 S001 §6.3 五问。指出过度防御、过度设计、偏题项和最小替代方案。返修时说明停止、简化或继续的证据。材料不足就明确缺口，不自行查库、改文件或转派。
- 开发或复审先查 [复用索引](review/COMPONENTS.md) 和 [测试矩阵](review/TEST_MATRIX.md) 的相关行。
- 涉及 Android，先在仓库根执行 `powershell.exe -NoProfile -File review/tools/android-check.ps1`，再查 [验证工具入口](review/VALIDATION.md)。PATH 为空不能推出 SDK 未安装。
- 只读审查与独立复审按 [协作规范](review/specs/S007-协作与成本控制.md) 交接。实际没有第二个独立上下文时，结论只能是自检或待复审。


## 新会话与验证

开发或复审从 [交接摘要](review/HANDOFF.md) 核对实际分支、范围和授权，按 [场景协议](review/SCENARIOS.md) 定向选测。仅用户指派时执行 [T-P3-034 WebView 固化任务](review/tasks/T-P3-034-WebView验证固化.md)。Windows 默认 powershell.exe，PowerShell 7 可换用 pwsh。不要把原生启动当作 WebView 通过。
