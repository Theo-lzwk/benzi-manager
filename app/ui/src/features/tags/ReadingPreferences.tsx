import { useCallback, type ReactNode } from "react";
import { usePageState } from "../../state/pageMemory";
import { Icon } from "../../components/Icon";
import {
  commands,
  type ReadingSettings,
  type ReadingCommand,
  type ReadingTarget,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";

const pageSize = 32;

export function ReadingPreferences({
  settings,
  openDictionary,
  dirty,
  busy,
  loading,
  prepare,
}: {
  settings: ReadingSettings;
  openDictionary: (section: "名称对照表") => void;
  dirty: boolean;
  busy: boolean;
  loading: boolean;
  prepare: (
    command: ReadingCommand,
    title: string,
    action: string,
    message: ReactNode,
  ) => void;
}) {
  const [term, setTerm] = usePageState("readingTerm", "");
  const [limit, setLimit] = usePageState("readingLimit", pageSize);
  const [favoritesOnly, setFavoritesOnly] = usePageState(
    "readingFavoritesOnly",
    false,
  );
  const query = normalizeTag(term);
  // 管理快照不含未学习的标签。不能把旧查找的名称、分类和 ID
  // 拼到新修订上确认，即使查找词未变、同一 ID 仍存在。
  const { revision } = settings;
  const extra = useResource(
    useCallback(
      async () =>
        query && !favoritesOnly
          ? {
              query,
              revision,
              tags: await commands.tagsList({
                namespace: null,
                prefix: query,
                limit: 24,
              }),
            }
          : null,
      [query, favoritesOnly, revision],
    ),
  );
  const targets = new Map(settings.targets.map((tag) => [tag.tag, tag]));
  const blocked = new Set(settings.blocks.map((block) => block.tag));
  const rows = settings.targets.filter(
    (row) =>
      (!favoritesOnly || row.favorite) &&
      normalizeTag(row.name).includes(query),
  );
  const matches =
    !loading &&
    extra.value?.query === query &&
    extra.value.revision === revision
      ? extra.value.tags
      : undefined;
  const failed = !loading && query && !favoritesOnly && extra.error;
  if (matches && !favoritesOnly) {
    for (const tag of matches) {
      if (!targets.has(tag.id))
        rows.push({
          tag: tag.id,
          name: tag.name,
          namespace: tag.namespace,
          works: 0,
          favorite: false,
          silenced: false,
        });
    }
  }
  function preference(row: ReadingTarget) {
    const action = row.favorite ? "取消常用" : "设为常用";
    const name = displayTagName(row.namespace, row.name);
    return (
      <li key={row.tag}>
        <div>
          <strong>
            {tagNames[row.namespace]} · {name}
          </strong>
          <p className="tag-settings-hint">
            主动选择 {row.works} 部{row.favorite && " · 常用"}
            {row.silenced && " · 不再提示"}
            {blocked.has(row.tag) && " · 已屏蔽"}
          </p>
        </div>
        <button
          disabled={dirty || busy || (loading && !!query)}
          aria-label={action + " " + name}
          aria-description={tagNames[row.namespace]}
          onClick={() =>
            prepare(
              { kind: "favorite", tag: row.tag, value: !row.favorite },
              action,
              "确认" + action,
              <>
                <p>
                  {tagNames[row.namespace]} · {row.name}
                </p>
                <p>
                  {row.favorite
                    ? "仅取消本库常用，保留已有作品标签。"
                    : "本库已授权分类下，后续打开作品时可自动采纳。设为常用不会新增授权、解除屏蔽或覆盖本作否决。"}
                </p>
              </>,
            )
          }
        >
          <Icon name="star" />
          {action}
        </button>
      </li>
    );
  }
  return (
    <section className="tag-settings-panel" aria-label="常用和学习记录">
      <div className="tag-settings-heading">
        <h3>常用和学习记录</h3>
        <button onClick={() => openDictionary("名称对照表")}>
          <Icon name="arrow" />
          管理次级 Tag
        </button>
      </div>
      <p className="tag-settings-hint">
        同一部作品只计一次。选过「不再提示」仍可手动设为常用。
      </p>
      {dirty && <p role="status">请先保存或放弃上方的阅读设置修改。</p>}
      <div className="tag-presets">
        <input
          aria-label="查找本库标签"
          type="search"
          value={term}
          onChange={(event) => {
            setTerm(event.target.value);
            setLimit(pageSize);
          }}
          placeholder="输入名称查找本库已有标签"
        />
        <label>
          <input
            type="checkbox"
            checked={favoritesOnly}
            onChange={(event) => {
              setFavoritesOnly(event.target.checked);
              setLimit(pageSize);
            }}
          />{" "}
          只看常用
        </label>
      </div>
      {failed && <button onClick={extra.reload}>重试查找本库标签</button>}
      {rows.length > 0 ? (
        <ul className="tag-settings-list">
          {rows.slice(0, limit).map(preference)}
        </ul>
      ) : (
        <p>
          {failed
            ? "查找本库标签失败。"
            : query && !favoritesOnly && !matches
              ? "正在查找…"
              : query
                ? "未找到匹配标签。"
                : favoritesOnly
                  ? "还没有常用标签。"
                  : "还没有学习记录，可查找已有标签并设为常用。"}
        </p>
      )}
      {rows.length > limit && (
        <button onClick={() => setLimit(limit + pageSize)}>加载更多标签</button>
      )}
    </section>
  );
}
