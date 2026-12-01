# 本子管理器

本子管理器是用于管理本地资料的应用。

## 目录结构

```text
AGENTS.md  README.md  CHANGELOG.md  .gitignore  .editorconfig  .gitattributes
本子管理器/          [忽略] Obsidian，Codex 不得读写
review/
  specs/            规格（Claude 写；Codex 只读）
  tasks/            任务书（Claude 写；Codex 只读）
  reviews/          交付说明（Codex 写）与审查记录（Claude 写）
  tools/            Claude 的调度工具（codex-dispatch.sh），Codex 不得修改
  samples/          [忽略] 私人样本，只读
app/
  Cargo.toml        Rust 工作区
  crates/core/      核心库（不依赖 Tauri）
  src-tauri/        Tauri 外壳
  ui/               React + TypeScript + Vite
  spikes/           性能验证程序（每个验证一个子目录）
  dictionaries/     内置词典 JSON
  plugins/          官方插件
  tests/fixtures/   可公开的测试样本（人工编写）
data/               [忽略] 运行期数据与基准测试输出
```

## 开发环境

需要 Windows、Visual Studio 2022 C++ 桌面开发工具、Rust stable MSVC 工具链、Node.js 24 或更高版本、corepack 提供的 pnpm、WebView2 运行时、CMake 和 NASM。设置环境变量 `BENZI_LIBRARY` 和 `BENZI_DATA_DIR`，分别指向只读资料库和可写数据目录。

在仓库根目录的 PowerShell 中运行：

```powershell
powershell -ExecutionPolicy Bypass -File app/scripts/check-env.ps1
```
