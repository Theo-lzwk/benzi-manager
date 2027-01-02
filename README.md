<p align="center">
  <img src="app/ui/src/assets/app-icon.png" width="96" height="96" alt="" />
</p>

<h1 align="center">本子管理器</h1>

在 Windows 上整理本地漫画和画集，按 Tag 找书，在电脑或 Android 手机上接着读。

[下载正式版](https://github.com/Theo-lzwk/benzi-manager/releases) · [更新记录](CHANGELOG.md)

**正式版 v0.4.6** 改善了后台检查广告时手动刷新的响应，减少了检查 ZIP 和 CBZ 作品时重复解析页面目录的次数。

以下图片使用合成样书，部分按钮和名称可能与当前版本略有差异。

## 1. 建库

从下载页选择 Windows 10 / 11 x64 安装版（`setup.exe`），或将便携版（`portable-x64.zip`）解压到可写目录。打开「资料库」，点 **添加根目录**，先选一个放着几本书的小文件夹。图片文件夹、ZIP 和 CBZ 都能读。

![山海画册资料库中的六本样书和各自的评分](docs/screenshots/library.png)

扫描和阅读默认保留原文件。移入回收站、删除压缩包里的广告页会改动原文件，开启索引副本会向原目录写入索引。

## 2. 按 Tag 整理

同一个 IP，有的书写着 `arknights`，有的写着 `アークナイツ`。在「Tag 管理」里，把两种写法归到「明日方舟」，再把常用的简称「粥」设为搜索词。书上统一显示「明日方舟」，找书时仍能用简称。

归到同一 Tag 的其他写法称为 **次级 Tag**，用来搜索的简称称为 **模糊关键词**。

![明日方舟的多语言写法和搜索词](docs/screenshots/tags.png)

## 3. 搜索

在资料库输入书名、系列名或已入库的 Tag。只想查标题时，输入 `title:夜航`。结果太多，可以再按评分或 Tag 筛选。

忘了书名，只记得写过「月亮一直跟着船走」？在桌面端搜 **月亮**，就能从当前库已保存的笔记里找回《夜航》。跨端搜索不匹配桌面笔记。

![《夜航》详情页中的 Tag、评分和写到月亮的笔记](docs/screenshots/detail.png)

## 4. 打开阅读

打开作品进入阅读，按 **D** 切换双页看跨页插画。单页阅读时按 **B** 收藏当前页，下次从「收藏」点缩略图就能回到这一页。

![双页阅读《夜航》，工具栏可切换翻页方向和布局](docs/screenshots/reader.png)

**在手机上接着读**需安装同版本的 Android 8.0+ 伴侣客户端。在电脑的「设置 → 跨端访问」开启共享，手机扫码配对。阅读时请保持电脑端运行，并确保手机能连到电脑。

## 隐私与联网

资料库、笔记和阅读进度保存在本机。跨端访问默认关闭，开启后请只给需要修改资料的人授予管理员权限。只读访客可以在作品详情看到笔记正文，无法编辑笔记或标签。共享前请确认笔记适合对方阅读。

桌面端默认向 GitHub 检查版本更新，可在设置中关闭。在线查找标签会向你选择的来源发送查询词或作品编号。开启片假名联网注音后，显示标题时会将其中的片假名词发给翻译服务。希望离线使用时，关闭更新检查，保留本地词典和本地元数据查找即可。

## 接下来的计划

v0.4.7 聚焦跨端性能，计划缩短认证过程中持有锁的时间，复用访问非当前资料库所需的资源，减少手机端并发请求的等待。

作品自带标签搜索、笔记检索、Tag 查重与合并预览、导航恢复等后续方向见[产品路线图](review/specs/ROADMAP.md#版本目标与完成条件)。

<details>
<summary>从源码启动 Windows 桌面端</summary>

桌面端使用 Rust、Tauri 和 React，Android 客户端使用 Kotlin。请准备 Visual Studio 2022 的 C++ 桌面开发工具、[项目指定的 Rust MSVC 工具链](app/rust-toolchain.toml)、Node.js 24+、pnpm、WebView2、CMake 和 NASM。可通过 Corepack 启用 pnpm。

在仓库根目录打开 PowerShell，运行以下命令。

```powershell
powershell -ExecutionPolicy Bypass -File app/scripts/check-env.ps1
pnpm -C app/ui install --frozen-lockfile
pnpm -C app/ui build:mobile
$env:TAURI_APP_PATH = (Resolve-Path 'app/src-tauri').Path
$env:TAURI_FRONTEND_PATH = (Resolve-Path 'app/ui').Path
pnpm -C app/ui tauri dev
```

</details>

内置片假名词表源自 EDRDG 的 JMdict，采用 CC BY-SA 4.0 许可。[词表来源与署名](app/crates/core/resources/katakana_en.LICENSE.md)
