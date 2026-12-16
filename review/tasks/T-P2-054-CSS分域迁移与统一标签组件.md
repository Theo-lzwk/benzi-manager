---
编号: T-P2-054
标题: 样式回归测试入口、按功能域迁移 CSS 与统一标签基础组件
阶段: P2 第十五批（D12.0）
型号: gpt-6.3-astra · 推理档位 medium（自审：gpt-6.2-sol · high）
前置: 规格 S001 D1.12、S003 D12.0 §16.1–§16.2；从 main（v0.2.42）开分支
可并行: 否（串行推进；T-P2-055 依赖本任务）
文档版本: D1.0
---

# T-P2-054 · CSS 分域迁移与统一标签基础组件

## 背景
`App.css` 目前超过 2,600 行、占全部手写 CSS 规则块约 75%，多处规则散落覆写（筛选块、详情标签按钮尺寸、设置页标题对齐），且两处布局测试直接读取 `App.css` 文件文本。同时，详情页标签、摘要标签、待确认建议标签与筛选条件块结构各自散写。本任务按确认单 10 和 11 完成样式解耦与标签基础结构统一，为 `T-P2-055` 拆分大组件铺平道路。

规格见 `review/specs/S003-P2功能契约.md` §16.1、§16.2。

## 允许修改的路径
- `app/ui/src/theme/tokens.css`
- `app/ui/src/App.css`
- `app/ui/src/styles/**`（新建基础/外壳/通用组件样式表及测试加载辅助模块）
- `app/ui/src/app/settings.css`（或 `app/ui/src/features/**/ *.css`，按功能目录新建对应样式表）
- `app/ui/src/app/displayLayout.test.mjs`、`app/ui/src/features/suggestions/suggestionsLayout.test.mjs`
- `app/ui/src/components/TagChip.tsx`、`app/ui/src/components/TagChip.test.tsx`（新建）
- `app/ui/src/features/detail/DetailPage.tsx`、`app/ui/src/features/detail/DetailDrawer.tsx`、`app/ui/src/features/detail/DetailPage.test.tsx`
- `app/ui/src/features/suggestions/SuggestionTags.tsx`、`app/ui/src/features/suggestions/SuggestionsPage.test.tsx`
- `app/ui/src/features/library/FilterBar.tsx`、`app/ui/src/features/library/LibraryFeatures.test.tsx`
- `review/reviews/T-P2-054-*`

不改 Rust、不改 IPC 绑定、不引入任何新 CSS 框架或第三方依赖；不改动 `viewer.css`、`duplicates.css`、`favorites.css`、`lookup.css`、`online.css` 的既有行为。

## 具体要求

### 1. 先改布局测试入口并建样式回归保障（确认单 10 前置）
- 在 `app/ui/src/styles/` 新增纯 Node 测试加载助手（例如 `loadCss.mjs`），从指定 CSS 入口递归展开本地 `@import "./..."` / `@import "../..."` 并拼接成完整样式文本（按真实层叠顺序，含循环引用保护）。
- 改造 `app/ui/src/app/displayLayout.test.mjs` 与 `app/ui/src/features/suggestions/suggestionsLayout.test.mjs`，改用该助手从 `App.css`（及 `theme/tokens.css`）加载展开后的完整样式，避免拆分 CSS 后误报或漏测。
- 新增样式回归测试（可放入 `displayLayout.test.mjs` 或新 `stylesLayout.test.mjs`）：核实确认单指出的三处高危样式规则在拆分后依然生效且不互相污染：
  1. 筛选条件块与热门标签的圆角、间距和移除按钮尺寸互不冲突；
  2. 详情页与摘要抽屉里的标签间距、按钮尺寸与换行行为一致；
  3. 设置页标题保持靠左（限定在 `.settings-page` 内），主页标题保持两端对齐，互不依赖覆写顺序。

### 2. 按功能域迁移 CSS（S003 §16.1 / 确认单 10）
- 沿用现有普通 CSS 与主题变量，不在本轮引入 CSS Modules/Tailwind/CSS-in-JS，也不按行数机械硬切。
- 在 `app/ui/src/theme/tokens.css` 补充统一的基础变量（如常用间距、控件高度变量，保留现有全部颜色和圆角值不变）。
- `app/ui/src/App.css` 精简为清晰的全局入口，按确定的层叠顺序 `@import` 以下层次（先基础、再通用组件、再页面功能域）：
  1. `styles/base.css`（全局重置、字体、滚动条、基础按钮/输入/单选/复选/开关）；
  2. `styles/shell.css`（窗口外框、侧栏收起/展开、底栏状态条、片假名注音基础样式）；
  3. `styles/components.css`（通用标签 `TagChip`、对话框/确认框、Toast、右键菜单、评分控件、搜索与补全浮层等）；
  4. 功能域样式表（页面规则严格限定在各自容器内）：
     - `features/library/library.css`（资料库封面墙、文字列表、筛选栏、正在筛选条件块、合集）；
     - `features/detail/detail.css`（作品摘要抽屉、独立详情页、翻看网格、广告页区块）；
     - `features/suggestions/suggestions.css`（待确认页、建议标签）；
     - `app/settings.css`（设置页，限定 `.settings-page` 容器）；
     - `styles/pages.css`（主页、阅读历史、根目录、文件夹含义、标签设置、统计页等其余主界面页面）。
- 逐一核对原 `App.css` 中被拆分/覆盖的规则，**确保迁移后最终渲染外观与迁移前一致**（零视觉回归）。

### 3. 统一标签基础结构（S003 §16.2 / 确认单 11）
- 新建 `app/ui/src/components/TagChip.tsx`，抽离统一的标签基础组件/变体，支持三类明确语义：
  1. **只读标签**（如摘要抽屉里的作品标签）：标签文本可点击筛选/跳转，无删除按钮；
  2. **可删除标签**（如详情页的作品标签、`FilterBar` 的「正在筛选」条件块与搜索条件）：支持主标签点击动作 + 独立的移除/删除按钮（统一使用对称 `<Icon name="close" />`），严格分离两种语义——**移除筛选条件绝不删除作品标签，删除作品自动标签仍保留原确认对话框**；
  3. **待确认标签**（`SuggestionTags.tsx` 与摘要抽屉的建议标签）：保留虚线边框、低置信度样式、`接受` / `忽略` 按钮及 `Enter` / `Delete` 快捷键，长文本可换行且操作按钮不压缩（`flex-shrink: 0`）。
- 将 `DetailDrawer.tsx`、`DetailPage.tsx`、`SuggestionTags.tsx` 与 `FilterBar.tsx` 的标签渲染接入 `TagChip`，保持现有全部 `aria-label`、tooltip、键盘焦点、右键/双击和点击行为 100% 兼容，不破坏既有测试。

## 测试
1. `TagChip.test.tsx`：
   - 覆盖只读、可删除、待确认三种变体：长文本换行/截断、`title` 提示、鼠标点击、键盘焦点与快捷键；
   - 明确断言筛选条件移除回调与作品标签删除回调语义分离、不串扰。
2. 布局与样式回归测试：
   - `displayLayout.test.mjs`、`suggestionsLayout.test.mjs` 与新增样式边界断言全部通过（从 `App.css` 递归展开所有 `@import`）；
   - 验证 `pnpm -C ui build` 成功将所有 `@import` 样式正确打包。
3. 现有全部 37 个前端测试文件（379+ 项）与 Rust 质量关卡全部通过。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过 |
| 2 | 第 1–3 项测试齐全并通过，无跳过或空断言 |
| 3 | `App.css` 变为清晰入口文件，样式按基础/组件/功能域归属清晰，交付说明附迁移后的文件清单、规则分布与代表页面（主页/资料库/详情/设置/弹窗）核对截图或对照证据 |
| 4 | 严守 S001 §3：无真实文件名，无新增依赖，无禁止路径改动 |

## 交付
按 S001 §9 写 `review/reviews/T-P2-054-r1-交付.md`，提交信息写入调度提示指定的 `commit-msg.txt`。
