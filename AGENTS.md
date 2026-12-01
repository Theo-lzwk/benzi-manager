# AGENTS.md — 本子管理器

你是本项目的程序员。总工程师（Claude）负责设计和审查。开始任何工作前先读：
1. review/specs/S001-工程规范.md（必读，尤其是第 3 节「绝对禁止」）
2. 你被指派的任务书 review/tasks/T-*.md 以及它列出的其他规格

## 铁律
- 资料库（环境变量 BENZI_LIBRARY）只读。绝不写入、改名、删除其中的任何东西，也不在其中生成文件。
- 不读写 本子管理器/（Obsidian）。不提交 data/、review/samples/。
- 不把 review/samples/ 或资料库里的真实文件名写进代码、测试断言、提交信息或交付说明。
- 不修改 review/specs/ 和 review/tasks/。有疑问写进交付说明。
- 只改任务书允许修改的路径。不修改 review/tools/。只在本地提交：不推送、不合并 main、不打标签。
- 路径从环境变量 BENZI_LIBRARY / BENZI_DATA_DIR 读取，不写死。

## 常用命令（在 app/ 目录执行）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test

## 交付
写 review/reviews/<任务编号>-r<N>-交付.md（模板见 S001 第 9 节），提交到 task/<任务编号> 分支（不推送）。
