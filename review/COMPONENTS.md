# 公共能力索引

前端路径相对 `app/ui/src/`。按[模块导航](MODULES.md)核对实际调用方。优先直接复用，确有多个消费者时再抽取。局部文案、图标名和页面细节不登记。

| 复用场景 | 入口 | 共享边界 |
| --- | --- | --- |
| 主题与图标 | `theme/tokens.css`、`components/Icon.tsx`、`mobile/Icon.tsx` | 保持各端主题与可点击范围 |
| 菜单、反馈与返回 | `components/ContextMenu.tsx`、`components/Feedback.tsx`、`components/activeLayer.ts` | 焦点与顶层关闭顺序 |
| 桌面筛选和导航恢复 | `features/library/useLibraryFilters.ts`、`state/pageMemory.tsx` | 按库恢复条件与位置 |
| 标签展示、选择和写入 | `components/TagChip.tsx`、`features/tags/ExistingTagPicker.tsx`、`features/detail/tagAddition.ts` | 单条和批量共用选择逻辑，区分选择与新建 |
| 阅读标签与屏蔽 | `features/tags/BlockWrites.ts`、`features/tags/ReadingBlockActions.tsx` | 同一名单，区分正式 ID 和原词 |
| 离页和切库 | `state/departure.tsx`、`state/librarySwitch.ts` | 未保存状态、取消和迟到响应 |
| 移动导航与阅读 | `mobile/navigation.ts`、`mobile/scrollAnchor.ts`、`mobile/useSegmentSwipe.ts`、`mobile/usePinchScale.ts` | 返回、滚动恢复和触摸冲突 |
| 跨端服务 | `mobile/api.ts`、`app/crates/server/src/` | 复用鉴权和服务端权限判断，移动端不引入桌面 IPC |
