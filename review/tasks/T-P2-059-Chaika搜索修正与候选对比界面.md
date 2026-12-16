---
编号: T-P2-059
标题: Chaika 标题搜索参数修正与单作品多源候选对比体验升级
阶段: P2 第十六批试用修补（D13.1）
型号: gpt-6.3-astra · 推理档位 medium（自审：gpt-6.2-sol · high）
前置: 规格 S003 D13.1 §17.1、§17.5；从 main（v0.3.0）开分支
可并行: 否（串行推进）
文档版本: D1.0
---

# T-P2-059 · Chaika 搜索修正与多源候选对比界面

## 背景
来自用户 2026-12-17 的 `v0.3.0` 实机试用反馈：
1. 当前 Chaika 搜索发送 `GET https://panda.chaika.moe/jsearch/?gsp=<query>`，Chaika 将 `gsp` 视为分页标志并忽略其值，导致返回全站最新列表而非匹配作品。经实测确认，Chaika 真实标题搜索接口为 `GET https://panda.chaika.moe/jsearch/?gsp=&title=<query>`（命中返回匹配数组，无命中返回 `{"count":0,"galleries":[]}`）。
2. 在单作品多源查找弹窗中，候选列表较窄且缺少与本地作品的直观对照（未把本地作品的标题/页数/已有作者社团信息与候选原题、日文标题、页数差值、预览标签放在一起），用户难以判断哪条候选才是正确作品。

## 允许修改的路径
- `app/crates/core/src/plugins/chaika.rs`
- `app/crates/core/tests/plugins.rs`
- `app/ui/src/features/tags/OnlineLookup.tsx`、`app/ui/src/features/tags/OnlineLookup.test.tsx`、`app/ui/src/features/tags/lookup.css`
- `app/ui/src/mocks/libraryMock.ts`（如需补充合成预览标签/日文标题供测试与开发预览）
- `review/reviews/T-P2-059-*`

不改数据库迁移，不改 IPC 契约（`MetadataCandidateDto` 已含 `title`、`titleJpn`、`category`、`pageCount`、`language`、`tagsPreview`、`pageMatch`、`relatedProviders`），不新增第三方依赖，所有测试 100% 离线。

## 具体要求

### 1. 修正 Chaika 标题搜索 URL（`app/crates/core/src/plugins/chaika.rs`）
- `Chaika::search(q)` 改为调用 `query_url("https://panda.chaika.moe/jsearch/?gsp=&title=", q)`。
- 核查并更新 `app/crates/core/tests/plugins.rs` 中 Chaika 搜索 URL 断言（确认为 `https://panda.chaika.moe/jsearch/?gsp=&title=...`），同时保留空结果 `{"count":0,"galleries":[]}` 返回空列表、`lookup` 走 `/api/?gallery=` / `/api/?gid=` 的全部既有测试。

### 2. 升级单作品多源查找与候选对比弹窗（`OnlineLookup.tsx`、`lookup.css`）
- **合理加宽单作品查找弹窗**（如桌面宽度下最大宽度 `min(820px, 92vw)`，避免窄条挤压长标题），内部区块间距、表单行与候选卡片排版整洁（深浅主题均清晰易读）。
- **固定本地作品对照头**：
  - 打开单作品弹窗读取 `workGet({ workId })` 时，同时拿到本地作品的 `card.title`、`card.pageCount` 与已有 `detail.tags`（提取本地已有 `author` / `circle` / `ip` / `language` 标签，作为本地对照摘要展示在弹窗顶部，例如「本地参考：页数 N · 作者 … · 社团 … · 原作 …」）。
- **候选卡片强化对照信息**：
  - 每条候选同时展示：
    1. 主标题 `title` 与副标题 `titleJpn`（当 `titleJpn` 非空且与 `title` 不同时单独一行清晰显示，便于日文原题与英文译题对照）；
    2. 页数与本地页数的直观对照标记（如 `24 页 · 页数一致`、`25 页 · 差 1 页`、`12 页 · 差 12 页`、`未知页数`）、语言与分类；
    3. 关键预览标签摘录（从 `tagsPreview` 优先提取 `artist:` / `group:` / `parody:` / `character:` / `language:` 等辨识度最高的标签，最多展示 6–8 条紧凑标签徽标，无预览标签时不占空行）；
    4. 来源徽标（`E-Hentai` / `Chaika` / `Hitomi` / `离线数据包`）、外部编号 `#externalId` 与关联来源 `relatedProviders`。
  - 保留既有安全契约：打开弹窗不自动发联网请求；发请求前明确显示目标来源、允许域名与待发送搜索词/编号；单源报错（如 E-Hentai 451）与其余来源候选并存；进入「标签差异预览」后用户勾选确认再写入。

## 测试
1. `app/crates/core/tests/plugins.rs`：断言 `chaika.search(...)` 生成 `https://panda.chaika.moe/jsearch/?gsp=&title=...`，空结果返回空 `Vec`，畸形 JSON 返回 `ParseFailed`。
2. `app/ui/src/features/tags/OnlineLookup.test.tsx`：
   - 验证单作品弹窗顶部展示本地作品对照信息（标题、页数及已有作者/社团等标签）；
   - 验证候选卡片展示 `titleJpn`、页数差异提示与来自 `tagsPreview` 的作者/社团等对照标签；
   - 保持既有 12 项测试全部通过。
3. S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过 |
| 2 | Chaika 标题搜索改为 `https://panda.chaika.moe/jsearch/?gsp=&title=<query>` 并有离线单测断言 |
| 3 | 单作品多源弹窗直观呈现本地对照摘要与候选 `titleJpn` / 页数差异 / 预览标签，原有隐私明示与源隔离不退化 |
| 4 | 严守 S001 §3：无真实文件名，无资料库写入，无新增依赖，无未授权禁用调用 |

## 交付
按 S001 §9 写 `review/reviews/T-P2-059-r1-交付.md`，提交信息写入调度提示指定的 `commit-msg.txt`。
