# AGENTS.md — 本子管理器

Codex 与 Gemini 共用本入口。用户指定本轮角色和执行方式。下文程序员约束同样适用于其他模型的开发角色，总工程师遵循 S001 职责边界。

1. 先读 [S001 工程规范](review/specs/S001-工程规范.md) 的 §1、§3 全部红线、§6、§7 和当前职责相关章节。总工首次接手通读现行规范。无需重复加载历史修订表或未使用的调度器细节。
2. 读当前任务的共同边界、分配编号、允许路径、验收要求和指定规格。按 [协作与成本控制](review/specs/S007-协作与成本控制.md) 留出返修、复审和交接余量。
3. 修改前查 [公共能力索引](review/COMPONENTS.md) 相关项，确认真实调用方。按 [测试矩阵](review/TEST_MATRIX.md) 选择检查并记录未测范围。
4. Android 验证先在仓库根运行 `powershell.exe -NoProfile -File review/tools/android-check.ps1`。详见 [工具、模拟器与真机验证](review/VALIDATION.md)。缺少 PATH 条目不能直接断言工具未安装。

## 铁律
- 资料库（环境变量 BENZI_LIBRARY）只读。绝不写入、改名、删除其中的任何东西，也不在其中生成文件。
- Codex 程序员不读写 本子管理器/（Obsidian）。**总工程师例外**：总工程师可读写 `本子管理器/反馈/`（投放 Markdown 试用确认与反馈单、查阅用户反馈）以及只读查阅 `本子管理器/` 下的设计文档。任何角色均不提交 `本子管理器/`、`data/`、`review/samples/`。
- 不把 review/samples/ 或资料库里的真实文件名写进代码、测试断言、提交信息或交付说明。
- Codex 程序员不修改 review/specs/ 和 review/tasks/（有疑问写进交付说明）；只改任务书允许修改的路径；不修改 review/tools/；只在本地提交，不推送、不合并 main、不打标签。
- 路径从环境变量 BENZI_LIBRARY / BENZI_DATA_DIR 读取，不写死。

## 总工程师试用交付与磁盘治理约定（S001 D1.20）
- Release 试用构建必须带 `--features custom-protocol`（`cargo build --release -p benzi-manager --features custom-protocol`），直接覆盖 `app/target/release/benzi-manager.exe`，不新建子目录。
- 涉及桌面端页面改版的任务书须核实目标源码是否在 `app/ui/src/features/**`，严禁漏放行目录导致绕道打补丁；桌面端与移动端 UI 改版交付前均须完成实机/截屏视觉自检。
- 试用确认与反馈单统一使用 Markdown（`.md`）格式，直接放到 `本子管理器/反馈/`。
- 磁盘治理红线：保留 `data/library.db*`、`data/thumbs.db*`、`data/backups/`、`app/target/release`、共享缓存（`pnpm-store`/`crates-mirror`）及最近 10 次 `data/codex-runs/` 供开发排错；禁止遗留 `cargo-home/<TASK>`、`cargo-review-*-target` 或 `data/` 下一次性测试沙箱；阶段合线/发版前巡检 `app/target/debug` 超 `15 GB` 即清理。

## 常用命令（在 app/ 目录执行；按 S001 D1.15 按改动范围执行，发版前在 main 跑全量）
- 纯前端改动（未改 Rust 时跳过 cargo）：
  pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test <相关测试文件>
- 后端改动（只跑受影响 crate 与相关测试，未改前端时跳过 pnpm）：
  cargo fmt --all -- --check
  cargo clippy -p <crate> --all-targets -- -D warnings
  cargo test -q -p <crate> <相关过滤词>
- 发版 / Release 前全量回归（总工程师在 main 运行）：
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test -q --workspace
  pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test && pnpm -C ui build

## 交付
写 review/reviews/<任务编号>-r<N>-交付.md（模板见 S001 第 9 节），提交到 task/<任务编号> 分支（不推送）。


## 新会话与验证

从 [交接摘要](review/HANDOFF.md) 核对实际分支、范围和授权，按 [场景协议](review/SCENARIOS.md) 定向选测。仅用户指派时执行 [T-P3-034 WebView 固化任务](review/tasks/T-P3-034-WebView验证固化.md)。Windows 默认 powershell.exe，PowerShell 7 可换用 pwsh。不要把原生启动当作 WebView 通过。
