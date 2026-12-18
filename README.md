<p align="center">
  <img src="app/src-tauri/icons/icon.png" alt="本子管理器应用图标" width="96" height="96" />
  &nbsp;&nbsp;&nbsp;&nbsp;
  <img src="app/ui/src/assets/app-icon.png" alt="本子管理器界面图标" width="96" height="96" />
</p>

<h1 align="center">本子管理器</h1>

<p align="center">
  一款专为 <strong>Windows</strong> 打造的本地漫画 / 图集资料库管理与阅读器。<br />
  采用 <strong>Rust + Tauri + React</strong> 构建，安装包仅约 7 MB，主打<strong>本地优先、资料库默认只读安全、流畅大库浏览与 Windows 11 原生玻璃外观</strong>。
</p>

---

## 核心功能

- **多目录与移动硬盘管理**：同时管理多个本地文件夹与外接移动硬盘（按卷序列号识别，拔掉硬盘时优雅标记离线，插回自动恢复），支持文件夹、ZIP、CBZ 直接入库与增量监控扫描。
- **高效浏览与搜索筛选**：支持封面墙 / 文字列表双视图、数万本级别的虚拟化流畅滚动、全文与标签组合检索、智能合集、评分、按入库/阅读时间/页数/随机排序，以及一键隐藏或清理失效记录。
- **内置轻量阅读器**：支持单页 / 双页 / 条漫长图、日漫从右到左翻页、快捷键与鼠标侧键操作、页面收藏、阅读历史与进度记忆、广告页识别与一键跳过。
- **标签体系与多源补标**：支持按作者、社团、原作、角色、内容等命名空间管理标签、别名合并与文件夹规则自动打标；支持 E-Hentai、Chaika、Hitomi 及本地离线数据包查找标签，并在预览差异后按需导入。
- **片假名终结者（标题注音）**：为日文标题中的片假名外来语自动标注中文释义，支持 Google 翻译（联网）与内置 JMdict 本地词典（离线）切换。
- **作品评价与个人整理**：支持 0–10 分半星评分、作品感想与笔记、重复作品检测对比（精确/同版本/疑似）与阅读数据统计。
- **Windows 11 原生外观与细节**：内置亚克力玻璃（Acrylic）、云母玻璃（Mica）、柔光渐变与纯色四种材质，支持深浅双主题与「FCK 圆角」全局直角风格，自带应用内 Ed25519 签名自动更新与数据库自动备份。

---

## 安全与隐私承诺

- **本地优先，默认离线**：所有索引、缩略图、评分、收藏与感想笔记均保存在本地 SQLite 数据库中，不强制登录、不上传你的本地文件清单。
- **资料库默认只读**：扫描与阅读绝不修改你的原始文件；仅在你主动确认「移到回收站」「删除广告页」或手动开启「资料库索引副本」时才会执行对应受控操作。

---

## 下载与安装

前往右侧 **[Releases](https://github.com/Theo-lzwk/benzi-manager/releases)** 页面下载最新版本（支持 Windows 10 / 11 x64）：

- **正式安装版（推荐）**：下载 `benzi-manager-*-x64-setup.exe`，中文向导一键安装（无需管理员权限），数据自动保存在 `%LOCALAPPDATA%\BenziManager\data`，支持软件内一键检查并自动更新。
- **绿色便携版**：下载 `benzi-manager-*-portable-x64.zip`，解压后直接运行 `benzi-manager.exe`，数据保存在程序同级 `data\` 目录中，拷走即用。

---

## 自行构建（开发者）

需要 Windows、Visual Studio 2022 C++ 桌面开发工具、Rust stable MSVC 工具链（见 `app/rust-toolchain.toml`）、Node.js 24+、pnpm（通过 Corepack 启用）、WebView2 运行时、CMake 和 NASM。

```powershell
# 检查本机开发环境
powershell -ExecutionPolicy Bypass -File app/scripts/check-env.ps1

# 安装前端依赖并启动开发调试
pnpm -C app/ui install
pnpm -C app/ui tauri dev
```

查看完整版本记录请参阅 [CHANGELOG.md](CHANGELOG.md)。
