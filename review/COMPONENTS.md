# 公共能力索引与复用规则

以下为查找入口，前端路径相对 `app/ui/src/`。先用 `git grep -n` 核对当前实现和调用方。更新公共入口时同步修改对应行，无须登记页面私有函数。

| 需求 | 首查位置 | 需要保持的行为 |
| --- | --- | --- |
| 图标、收藏、评分 | components/Icon.tsx、materialIcons.ts、Rating.tsx，mobile/Icon.tsx、MobileRating.tsx | 同一语义共用图形，未选中仍可见，1–10 与 null |
| 菜单、排序、返回 | components/ToolbarPopover.tsx、features/library/LibraryToolbar.tsx、mobile/shared.tsx、mobile/LibraryView.tsx | 再点收起，关闭不穿透、不查询，键盘和系统返回 |
| 主题、设置 | theme/tokens.css、app/settingsStorage.ts、mobile/mobile.css、MobileSettingsView.tsx | 复用语义色和既有偏好，检查浅深色、大字和旧配置 |
| 卡片、历史、详情 | features/library、features/history、app/AppFrame.tsx、mobile/HistoryView.tsx | 封面裁剪与完整显示遵循偏好，历史按 workId 直达 |
| 筛选 | features/library/ActiveFilters.tsx、components/TagChip.tsx、mobile/filterChips.ts | 草稿与生效值分离，包含、排除、清空和范围互不误伤 |
| 导航、横滑 | mobile/App.tsx、navigation.ts、scrollAnchor.ts、useSegmentSwipe.ts、usePinchScale.ts、usePullToRefresh.ts | 旧滚动现场、手势冲突、身份隔离 |
| 阅读与图像 | features/viewer、mobile/FoldComicReader.tsx、usePagePreloader.ts | 未解码和缓存命中分别验证，缩放与翻页不串状态 |
| 作品附带元数据、自动 Tag | features/tags/LocalImportPanel.tsx、LocalImportResults.tsx、app/src-tauri/src/local_import.rs、app/crates/core/src/{local_metadata.rs,local_import.rs} | 读取 inspect_scope 后只读 preview。执行和撤销均核对库身份，复用在线词表的本地映射、别名和否决。禁止联网回退。 |
| 远程刷新 | app/crates/server/src、app/src-tauri/src/remote.rs、roots.rs、jobs.rs（仓库根相对路径） | 复用鉴权、管理员限制、增量任务队列和结果反馈 |
| 验证 | [测试矩阵](TEST_MATRIX.md)、[工具入口](VALIDATION.md) | [场景协议](SCENARIOS.md)，复用 android-check.ps1 与 test-android-check.ps1 |

## 设计与审查

优先直接调用、扩展已有参数、抽取确有多处消费者的公共逻辑，最后考虑独立实现。新增前写明最相近的旧入口、具体缺口、调用方、兼容策略及一条旧场景回归。复审检查改名复制、重复监听、状态双写、并存新旧请求和过度封装。

UI 先查既有颜色、图标、尺寸、间距、圆角、阴影、加载和错误反馈。保留平台特有的焦点、触摸热区和安全区。避免在移动端引入桌面 IPC。验证实际渲染、可点击范围和状态变化。非必要不锁定 CSS 属性顺序或字符串写法。
