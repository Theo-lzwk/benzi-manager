# 模块导航

以[当前基线](HANDOFF.md)的源码为准。前端、桌面宿主和核心路径分别相对 `app/ui/src/`、`app/src-tauri/src/` 和 `app/crates/core/src/`。先追调用方，再查[公共能力](COMPONENTS.md)及[测试矩阵](TEST_MATRIX.md)。

| 操作 | 前端 → 宿主 → 核心 | 验证入口 |
| --- | --- | --- |
| 搜索、筛选与合集 | `features/library/useLibraryFilters.ts` → `library.rs`、`collections.rs` 的 with_search → `query/desktop.rs`，建议词走 `query/assist.rs` | desktop_search、library_search |
| 标签选择与批量写入 | `features/detail/tagAddition.ts`、`features/library/BatchActions.tsx` → `library/tag_operations.rs` → `db/repo/tags/selection.rs` | TagAddition、BatchTagInput、tag_safety |
| 词表、映射与导入 | `features/tags/LocalImportPanel.tsx` → `ipc/credentials.rs`、`local_mapping.rs`、`local_import.rs` → `local_metadata/mapping.rs`、`local_import.rs` | local_metadata、local_import |
| 阅读标签与屏蔽 | `features/readingTags/ReadingTagsPanel.tsx`、`features/tags/BlockManagement.tsx` → `ipc/reading_tags.rs` → `reading_tags/access.rs`、`reading_tags/actions.rs` | reading_tags、reading_actions |
| 阅读进度 | `features/viewer/useReaderProgress.ts` → `library.rs` 的 progress_set → `db/repo/history.rs` | Viewer、reading_history |
| 扫描与监听 | `features/roots/RootsPage.tsx` → `roots.rs`、`jobs.rs` → `scan/` | scanner |
| 切库、隔离与备份 | `state/librarySwitch.ts` → `selection/`、`partition/` → `db/backup.rs`、`db/migrate.rs` | librarySwitch、switching、migrations |
| 跨端访问 | `mobile/api.ts` → `app/crates/server/src/`，原生桥另查 `mobile/native.ts` 和 `android/app/src/main/java/` | mobile、[WebView 场景](SCENARIOS.md) |

桌面 IPC 从 `ipc/runtime.ts` 反查生成的 `ipc/bindings.ts` 和 `app/crates/ipc/src/contract.rs`。涉及状态写入时反查同一命令的其他调用方及失败恢复。
