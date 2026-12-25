# AGENTS.md — 本子管理器

本文件首先面向本项目的程序员（Codex）；当代理担任**总工程师**角色负责设计、审查、合线与发版时，遵循 S001 中的总工程师职责边界。开始任何工作前先读：
1. review/specs/S001-工程规范.md（必读，尤其是第 3 节「绝对禁止」）
2. 你被指派的任务书 review/tasks/T-*.md 以及它列出的其他规格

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
  pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test

## 交付
写 review/reviews/<任务编号>-r<N>-交付.md（模板见 S001 第 9 节），提交到 task/<任务编号> 分支（不推送）。
