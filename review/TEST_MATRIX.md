# 测试分级与回归矩阵

从 [S001 §6](specs/S001-工程规范.md) 规定的检查起步。以下为按影响范围选择的测试，命令除另注外在 app 目录执行。先看基线差异、调用方、共享状态和资源依赖。多类修改取并集，去重后运行。未知影响、公共接口或结果不稳定时升一级。授权和数据保护要求始终适用。

| 等级 | 触发条件 | 必做与可延后内容 |
| --- | --- | --- |
| L0 | 纯文档或注释 | 查差异、链接、命令和过时入口。脚本有行为改动时另测正反路径及清理，无需运行产品全量 |
| L1 | 单处图标、间距、文案 | 前端 lint、类型检查、受影响组件测试及局部视觉确认。通常无需 Rust、Gradle、七档全拍 |
| L2 | 单模块行为 | 对应端静态检查、模块用例、入口和返回、异常及旧缺陷回归。只测受影响尺寸 |
| L3 | 共享组件、跨端状态、鉴权、存储、原生桥 | 各受影响端检查、真实调用链集成、相邻旧场景、拒绝和并发路径。涉及 WebView 交互执行原生验证 |
| L4 | 最终合线和正式 Release | 总工在最终 main 按 S001 §6 跑一次全量，补移动构建、相关平台真机、必要专项与产物核验。保留远端 CI。候选分支试用另标范围 |

## 工具改动

验证工具单独检查正常、拒绝、超时与资源清理路径。Windows 脚本兼容 5.1 和 7。先查 [执行入口](VALIDATION.md) 和 [回归场景](SCENARIOS.md)，复用同一候选的证据。改动 AVD 生命周期时必须启动隔离实例。未执行的组合如实标注，不触发无关业务重编译。

## 定向执行

前端统一运行 `pnpm -C ui lint` 和 `pnpm -C ui typecheck`。下表前端的文件名接在 `pnpm -C ui test --maxWorkers=2` 后。先用 Vitest 的 -t 缩小复现，交付时覆盖整个受影响场景。确认实际命中测试数量，零命中不能判通过。文件移动后由修改者同步矩阵。

| 变化 | 定向入口 | 至少复核 |
| --- | --- | --- |
| 阅读器、评分、收藏 | Rating.test.tsx Viewer.test.tsx mobile.test.tsx | 空心、半心、清除、请求值、失败回滚 |
| 书架、历史、收藏 | LibraryPage.test.tsx libraryStore.test.ts HistoryPage.test.tsx FavoritesPage.test.tsx | 按实际调用方选取，返回原位、删除和权限 |
| 下拉、主题、设置 | Desktop.test.tsx SettingsPage.test.tsx mobile.test.tsx | 关闭零请求、触控不穿透、浅深色、大字 |
| 手机筛选与收藏 | filterChips.test.ts useSegmentSwipe.test.ts usePinchScale.test.ts usePullToRefresh.test.ts mobile.test.tsx | 草稿、横纵冲突、分段返回、账号隔离 |
| 扫描与迁移 | `cargo test -p benzi-core --test scanner --test scan_pages --test migrations` | 按模块选择，空包、合法残留 ZIP、备份、旧库升级和源文件只读 |
| 本地元数据与批次 | `cargo test -p benzi-core --test local_metadata --test local_import --test migrations --test tag_suggestions --test online`、LocalImportPanel.test.tsx、TagSettingsPage.test.tsx、mobile.test.tsx | L3 追加队列、扫描及受影响 IPC / HTTP 集成。验证损坏和冲突、旧预览、重启、否决、源树只读、人工保护和撤销，真实库不进自动化 |
| 跨端刷新 | mobile.test.tsx 加 `cargo test -p benzi-server -p benzi-manager` | 真实 HTTP 与队列、角色拒绝、同源、连点去重、切服晚到、旧客户端、源文件不变 |
| 多库及恢复 | core 的 registration、migrations 与宿主 registry、partition、selection、backup、ipc，App.test.tsx、MobileLibraries.test.tsx、mobile.test.tsx | 旧版结构、断点、源根、拆分与回执、同号 A/B/A、冷库和访客，WebView2 实际切换、Android WebView 返回，权限降低后拒绝旧请求 |
| 单作品阅读标签 | core 的 reading_tags、reading_actions、reading_history_keys、tag_suggestions、history_mapping_partition，ipc contract，manager 与 server 的 reading_tags，features/readingTags、DetailPage、Viewer、ReadingManagement、mobile/ | S011 §7、撤销不破坏手改、重放和同义去重、跨端回读、旧端与访客、各端清零隐藏，超限和失败不扣数 |
| 搜索及原词 | LibraryPage、LibraryFeatures、libraryStore、uiPrefs、TagChip、TagSettingsPage、DetailPage、App 及布局用例 | 关闭菜单查询增量为零，保留文本、包含、排除、作者和来源，防抖中点作者再前进和后退、按库恢复，长词与窄窗主题 |
| r4 已有标签与新建 | TagAddition、DetailPage、ReadingTagInput、BatchTagInput、LibraryFeatures，`cargo test -p benzi-core --test tag_safety`，宿主 IPC | 详情、抽屉、阅读与批量，回车和输入法、无命中、别名冲突、改名或删除后重试、切库与目标集变化。核真实 ID、只写一次 |
| r5 词库、待确认与正式标签删除 | TagManagement、TagSettingsPage、SuggestionsPage、AliasEditor、BlockManagement、ReadingManagement、App、LibraryFeatures 与 tag_safety 的 selection、references、deletion、anomalies、tracking | 词库默认正式列表，写法分组、无附属行、全格点击和两个加号。仅页签计数。单一屏蔽名单的单词、正式项、重叠、未解析、跨页、失败与过期。取消、过期确认、仍有引用、无引用、删后同名、回执与跨库保护 |
| r4 桌面已存笔记与自带词 | `cargo test -p benzi-core --test desktop_search`、核心 query::desktop、宿主 switching::desktop_search、服务端和移动端既有查询回归 | 授权开关、列表与分面、合集、未确认命中不写入、拒绝、撤权、缩减来源后重建、超额无半份结果、切库、备份恢复。远程不附带本地私有来源。标为忽略的压力用例另记口径与结果 |
| r5 桌面视觉与条件条 | displayLayout、LibraryFeatures、LibraryPage、TagChip、App、设置和主题用例，隔离交互和实图 | 三枚图标、无文字提示误读、浅深普通及强制色，悬停、按住、键盘、禁用、焦点。普通开关去描边且保留投影。筛选空行高 28px，上下各 4px。长词、多行、增减、跨密度、两行收一行后同点连击和滚动。验证只清搜索与筛选 |
| 安卓 Kotlin、Manifest、Gradle | [Android 验证入口](VALIDATION.md) 的单测、构建与隔离安装 | 原生启动、边缘返回、后台恢复、旋转、WebView 联动 |

示例快速复现 `pnpm -C ui test src/mobile/mobile.test.tsx -t "手机排序|手机菜单"`。单改主题无需跑扫描。小范围 Rust 改动先 fmt，再对受影响 crate 做 clippy 和相关 cargo test。纯前端通常跳过 Rust，涉及嵌入资源时必须额外核对产物。

## 执行顺序、复用和失败

- 前端与无资源依赖的后端检查可并行，默认预留约四分之一 CPU、内存及时间余量。资源紧张先降测试并发到 1。禁止并发重建同一输出目录。移动嵌入构建先完成 build:mobile，再执行依赖 dist-mobile 的 Rust 编译、文档测试和打包。Tauri 自带 beforeBuildCommand，避免额外手动重复构建。
- 仅复用同一源树、未提交差异、依赖锁、工具链、环境、功能开关和测试输入均可核对的成功结果。记录命令、候选 SHA、数量、耗时、失败及未测项。不同环境、无证据或共享入口变化时补跑。复审仅在怀疑真实阻断缺陷时定点运行 1 个最小复现用例。不可用旧报告替代最终发布门禁。
- 失败先保存错误、输入与版本，区分产品、测试、环境。修复后复跑原用例和调用链。偶发通过须保留首次失败，不得用反复重跑充当通过证明。覆盖风险未解决时明确阻塞或待验证。
- 常规、历史回归、集成、性能专项、人工专项分别标记。标记忽略的规模测试按相关性能风险触发，真实库检查仅在单独授权下只读执行。禁止一键运行所有 ignored 测试。
- 用例淘汰前逐项写明原保护行为、需求撤销或替代测试位置、反例和处理依据。慢、旧、偶发均不能单独作为删除理由。保留迁移、备份、权限、删除保护、只读、异常 ZIP 和状态恢复等防线。

## 待改善清单

| 观察 | 处理条件 |
| --- | --- |
| mobile.test.tsx 同时覆盖多个业务 | 按职责渐进拆分并共用 fixture，核对用例映射和行为覆盖 |
| CSS 字符串和规则顺序断言 | 不再新增 displayLayout 的 CSS 字符串正则断言。后续样式调整碰坏的脆性正则直接清理，布局行为用实际渲染或计算样式验证 |
| 翻页后立即断言下一张图片 | 复现预解码命中和异步分支，验证视图复位，独立记录偶发问题 |
| 多次手写浏览器场景 | 优先共用合成 API、视口、截图和触摸驱动。现有工具不足时明确缺口，禁止把临时脚本当作公共工具 |
