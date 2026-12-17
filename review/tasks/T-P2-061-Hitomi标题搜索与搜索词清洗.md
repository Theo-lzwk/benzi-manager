---
编号: T-P2-061
标题: Hitomi 静态索引标题搜索与默认搜索词清洗
阶段: P2 第十六批第二轮复测修补（D13.2）
型号: gpt-6.3-astra · 推理档位 medium（自审：gpt-6.2-sol · high）
前置: 规格 S001 D1.14、S003 D13.2 §17.1、§17.2、§17.6.1；从 main 开分支
可并行: 是（与 T-P2-063 路径无交集）
文档版本: D1.0
---

# T-P2-061 · Hitomi 标题搜索与搜索词清洗

## 背景
v0.3.0 复测中发现：
1. 当前网络环境下 `e-hentai.org` 网页搜索返回 `HTTP 451`，而 Chaika 全站仅约 2.1 万条较早期归档，导致多数现代同人志按标题搜索均返回 0 候选，无法完成候选对比与标签导入体验。
2. 实测 Hitomi 静态 CDN（`ltn.gold-usergeneratedcontent.net`，已在 `hitomi` 插件 `allowed_hosts` 中）直连 `200`、无反爬与地区限制，且官方静态 B-tree 索引（`galleriesindex/version`、`galleries.<ver>.index`、`galleries.<ver>.data`）支持标准 HTTP `Range` 分片读取（`206`），覆盖中/日/英数百万作品。
3. 前端 `OnlineLookup.tsx` 的 `clean(title)` 目前只移除方括号 `[...]`/`【...】`/`［...］`，保留了开头的展会圆括号如 `(C101)` 与末尾原作/附注圆括号，会严重干扰标题检索命中率；另外单作品标签差异预览页的「返回」按钮需要与全局统一改为 `<` 图标。

## 允许修改的路径
- `app/crates/core/src/plugins/mod.rs`
- `app/crates/core/src/plugins/hitomi.rs`
- `app/crates/core/tests/plugins.rs`
- `app/src-tauri/src/net.rs`
- `app/src-tauri/src/metadata.rs`
- `app/src-tauri/src/ipc/tests.rs`
- `app/ui/src/features/tags/OnlineLookup.tsx`、`app/ui/src/features/tags/OnlineLookup.test.tsx`、`app/ui/src/features/tags/lookup.css`
- `app/ui/src/mocks/libraryMock.ts`
- `review/reviews/T-P2-061-*`

不改数据库迁移，不改 IPC 契约类型（无需改 `benzi-ipc`），**不新增第三方 Cargo/npm 依赖**（SHA-256 在 `hitomi.rs` 内用标准 FIPS 180-4 纯 Rust 实现即可，配标准测试向量），所有单元测试 100% 离线。

## 具体要求

### 1. 插件多步检索接口与 `NetGuard` 二进制分片支持
- 在 `app/crates/core/src/plugins/mod.rs`：
  - 将 `PluginRequest::get` 保持或补充 `with_range(start: u64, end: u64)` 辅助构造，便于添加 `Range: bytes=start-end` 请求头。
  - 抽出可复用的搜索词校验函数（供 `query_url` 与 `Hitomi` 共用，保留路径、媒体/压缩包扩展名、32/40/64/128 位十六进制哈希、协议头、控制字符拦截）。
  - 在 `Plugin` trait 新增带默认实现的方法：
    ```rust
    /// 执行搜索（支持多步检索）；默认退回单请求 search + candidates。
    fn search_candidates(
        &self,
        query: &str,
        fetch: &mut dyn FnMut(PluginRequest) -> Result<Vec<u8>, PluginError>,
    ) -> Result<Vec<PluginCandidate>, PluginError>
    ```
    默认实现：调用 `self.search(query)?`，通过 `fetch` 取回字节并转 UTF-8（无效 UTF-8 返回 `ParseFailed`），再交给 `self.candidates(&body)`。
- 在 `app/src-tauri/src/net.rs`：
  - 扩展 `HostTransport` 支持返回原始字节 `send_bytes(&self, request: &PluginRequest, config: &Config) -> Result<(u16, Vec<u8>), E>`（保留 `send` 的默认或薄封装以免破坏已有测试替身，或直接统一测试替身）。
  - `NetGuard` 新增 `execute_bytes(&self, plugin: &dyn Plugin, request: PluginRequest, cancel: &AtomicBool) -> Result<Vec<u8>, E>`，严格复用全部安全校验（总开关、来源开关、HTTPS、`allowed_hosts`、禁重定向 3xx、响应体上限 `LIMIT`、取消信号、插件 `check_response`）。`execute` 复用 `execute_bytes` 并做 UTF-8 转换。
  - `Service` 暴露 `execute_plugin_bytes`。
  - 限流调整：`eh` 保持 4 次突发后 5 秒间隔、`chaika` 保持 500 ms；`hitomi` 静态 CDN 分片读使用轻量间隔（例如 `50 ms`，避免单次多词 B-tree 检索耗费十几秒）。
- 在 `app/src-tauri/src/metadata.rs`：
  - `metadata_search` / `search_with` 改调 `p.search_candidates(&args.query, &mut |r| send(p, r))`，离线源仍走既有 `offline_packs::search`。

### 2. 实现 Hitomi 静态 B-tree 关键词搜索（`app/crates/core/src/plugins/hitomi.rs`）
- 更新 `Hitomi::info()`：
  - `supports_search: true`
  - `default_enabled: true`
  - `description: "按关键词搜索，或按画廊编号/链接直查"`
  - `allowed_hosts: &["ltn.gold-usergeneratedcontent.net"]`（不新增域名）
- 更新 `Hitomi::check_response(status, _body)`：允许 `200` 与 `206`（Partial Content），其余沿用 `check_status`。
- 实现标准 FIPS 180-4 `sha256(&[u8]) -> [u8; 32]`（不引入新 crate，补 NIST 标准向量单测）。
- 实现 `Hitomi::search_candidates(query, fetch)`：
  1. 先做统一搜索词安全校验（不通过返回 `InvalidInput`）。
  2. 分词：将 `query` NFKC 规整并转小写，按空白与常见标点符号拆分（保留中日英文字与数字），去重并过滤 1 字符纯 ASCII 噪声，最多取前 **5** 个词；若无有效词返回 `Ok(vec![])`。
  3. 请求 `GET https://ltn.gold-usergeneratedcontent.net/galleriesindex/version`；去除首尾空白后校验为非空纯 ASCII 数字（最长 32 位，非法返回 `ParseFailed`）。
  4. 按官方 Hitomi B-tree 二进制格式（`B = 16`，单节点读取 `Range: bytes=<addr>-<addr+463>`，464 字节）：
     - 大端 `i32` `number_of_keys`（合理上限检查 `0..=B`），随后每条大端 `i32` `key_size`（`1..=32`）+ `key_size` 字节；
     - 大端 `i32` `number_of_datas`（必须等于 `number_of_keys`），随后每条大端 `u64 offset` + `i32 length`；
     - 随后 `B + 1` 个大端 `u64 subnode_addresses`；
     - 越界或负数一律返回 `ParseFailed`（严禁 panic/unwrap）。
     - 对每个词取 `sha256(token.as_bytes())[0..4]` 从 `addr = 0` 开始检索（最大深度 12；同次搜索缓存根节点字节，减少重复请求）。
  5. 对每个命中的 `(offset, length)`（校验 `length >= 4`）：
     - 仅按 `Range` 读取 `galleries.<ver>.data` 中 `[offset, offset + min(length, 4 + 4 * 10_000) - 1]`（单次读取严格不超过 40,004 字节）；
     - 解析大端 `i32 count` 与可用范围内的大端 `i32` gallery IDs（过滤 `<= 0`）。
  6. 多词合并策略：
     - 忽略无命中的词；若全部词无命中，返回 `Ok(vec![])`；
     - 若多个词命中，优先取全部命中词的严格交集（按 ID 降序/最新优先）；若严格交集为空，则按「命中词数降序、ID 降序」回退；
     - 最多取前 **8** 个画廊 ID。
  7. 逐条请求 `GET https://ltn.gold-usergeneratedcontent.net/galleries/{id}.js` 并复用 `self.metadata(&id.to_string(), &body)` 转为 `PluginCandidate`（补齐 `language` 从 `tags` 中 `language:` 提取，`tags_preview` 为 `raw_tags`）；单条遇到 `NotFound` / `ParseFailed` 跳过，若网络/超时/取消等致命错误正常向上返回。

### 3. 前端搜索词清洗与预览页返回图标（`OnlineLookup.tsx`）
- 改进 `clean(title)`：
  - 先去方括号 `[...]` / `【...】` / `［...］`；
  - 再剥离字符串开头的圆括号段（如 `(C101)`、`（同人イベント）`）与末尾连续的圆括号段（如 `(原作名)`）；
  - 若剥离圆括号后为空，回退到仅去方括号的结果，再为空则回退 `title.trim()`。
- 无候选提示改为：`没有候选，可精简搜索词、切换其他来源或改用直查。`
- 单作品「标签差异预览」页中的「返回」按钮改为无边框 `<` 图标按钮（复用 `<Icon name="previous" />`，保留 `aria-label="返回"` 与 `title="返回"`）。
- 检查 `app/ui/src/mocks/libraryMock.ts` 与 `OnlineLookup.test.tsx`，同步 Hitomi `supportsSearch: true`、`defaultEnabled: true` 与 `ipc/tests.rs` 断言。

## 测试
1. `app/crates/core/tests/plugins.rs`：
   - SHA-256 标准测试向量（空串、`"abc"`、UTF-8 多字节词）；
   - 构造合成二进制 B-tree（含根节点 + 子节点 + data 区段）与合成 `galleries/<id>.js`，离线测试 Hitomi 关键词单词命中、多词交集、严格交集为空时按命中数回退、无命中返回空、越界/畸形节点返回 `ParseFailed`、非法版本号拦截、隐私路径搜索词返回 `InvalidInput`；
   - 验证 `Hitomi::info()` 声明 `supports_search == true`、`default_enabled == true` 且 `allowed_hosts` 仅含 `ltn.gold-usergeneratedcontent.net`。
2. `app/src-tauri/src/net.rs`、`app/src-tauri/src/metadata.rs`、`app/src-tauri/src/ipc/tests.rs`：
   - 测试 `NetGuard::execute_bytes` 放行 `206`、拦截 3xx / 非白名单域名 / 取消；
   - 测试多源搜索包含 `hitomi` 与 `chaika` / `eh`，单源 451 时 `hitomi` 仍正常返回候选并带预览标签。
3. `app/ui/src/features/tags/OnlineLookup.test.tsx`：
   - 验证默认搜索词能正确剥离 `[社团]`、开头 `(C101)` 与末尾 `(原作)`，只留下核心标题；
   - 验证预览页「返回」图标按钮具备 `aria-label="返回"` 并正常退回候选列表。
4. S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过 |
| 2 | Hitomi 支持离线可测的静态 B-tree 关键词搜索，默认启用，所有请求经 `NetGuard` 且不新增域名、不新增依赖 |
| 3 | 默认搜索词清洗能剥离方括号及首尾展会/原作圆括号，预览页返回按钮改 `<` 图标 |
| 4 | 严守 S001 §3：无真实文件名，无资料库写入，无未授权联网 |

## 交付
按 S001 §9 写 `review/reviews/T-P2-061-r1-交付.md`，提交信息写入调度提示指定的 `commit-msg.txt`。
