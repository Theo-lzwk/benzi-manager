import { useCallback, useId, useState } from "react";
import { commands, type OnlineTag, type TagNamespace } from "../../ipc";
import { useResource } from "../../state/useResource";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { namespaces, tagNames } from "../detail/tagNames";
import "./online.css";

export function OnlineMappings({
  revision,
  changed,
}: {
  revision: number;
  changed: () => void;
}) {
  const [filter, setFilter] = useState<"all" | "unmapped" | "skip">("all");
  const [query, search] = useState("");
  const [term, submit] = useState("");
  const load = useCallback(
    () => commands.onlineTagsMapList({ search: null, unmapped: false }),
    [],
  );
  const lookup = useCallback(
    () =>
      term
        ? commands.onlineTagsMapList({ search: term, unmapped: false })
        : Promise.resolve([]),
    [term],
  );
  const rows = useResource(load, revision);
  const results = useResource(lookup, revision);
  const visible = rows.value?.filter((row) =>
    filter === "skip"
      ? row.pref === "skip"
      : filter === "all" || (!row.target && row.pref !== "skip"),
  );
  const showLookup = term && filter !== "skip";
  return (
    <section className="tag-list-panel online-mappings">
      <h3>在线 Tag 对照</h3>
      <form
        className="online-tools mapping-search"
        onSubmit={(e) => {
          e.preventDefault();
          if (filter === "skip") setFilter("all");
          submit(query.trim());
        }}
      >
        <label htmlFor="mapping-term">从词表添加</label>
        <input
          id="mapping-term"
          type="search"
          placeholder="原始名或中文名"
          value={query}
          onChange={(e) => {
            search(e.target.value);
            if (!e.target.value) submit("");
          }}
        />
        <button type="submit" disabled={!query.trim()}>
          <Icon name="search" />
          搜索词表
        </button>
        <label>
          <input
            type="checkbox"
            checked={filter === "unmapped"}
            onChange={(e) => setFilter(e.target.checked ? "unmapped" : "all")}
          />{" "}
          未对照
        </label>
        <label>
          <input
            type="checkbox"
            checked={filter === "skip"}
            onChange={(e) => setFilter(e.target.checked ? "skip" : "all")}
          />{" "}
          已屏蔽
        </label>
      </form>
      {showLookup && results.error && (
        <button onClick={results.reload}>搜索失败，重试搜索词表</button>
      )}
      {showLookup && !results.error && (
        <div>
          <p className="tag-settings-hint">
            {!results.value
              ? "正在搜索词表…"
              : results.value.length
                ? "可添加的 Tag（最多显示 50 条）"
                : "没有可添加的 Tag，请确认已下载词表。"}
          </p>
          {results.value?.map((row) => (
            <Row
              key={row.namespace + ":" + row.raw}
              row={row}
              changed={changed}
              add
            />
          ))}
        </div>
      )}
      {rows.error ? (
        <button onClick={rows.reload}>重试读取对照</button>
      ) : !visible ? (
        <p role="status">正在读取在线对照…</p>
      ) : visible.length === 0 ? (
        <p className="tag-settings-hint">
          {filter === "skip"
            ? "没有已屏蔽的 Tag"
            : filter === "unmapped"
              ? "没有未对照的 Tag"
              : "还没有在线对照。可离线搜索已下载的词表，或前往「词库与规则 → 中文词表」查看下载选项。"}
        </p>
      ) : (
        <div>
          {visible.map((row) => (
            <Row
              key={row.namespace + ":" + row.raw}
              row={row}
              changed={changed}
            />
          ))}
        </div>
      )}
    </section>
  );
}

function Row({
  row,
  changed,
  add = false,
}: {
  row: OnlineTag;
  changed: () => void;
  add?: boolean;
}) {
  const { raw, namespace, zh, pref, target, encounters } = row;
  const [editing, edit] = useState(false);
  const [busy, setBusy] = useState(false);
  const { report } = useFeedback();
  async function save(
    action: string,
    name: string | null = null,
    ns: TagNamespace | null = null,
  ) {
    setBusy(true);
    try {
      await commands.onlineTagsMapSet({
        namespace,
        raw,
        action,
        target: name,
        namespaceOverride: ns,
      });
      edit(false);
      changed();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className={pref === "skip" ? "online-row term-blocked" : "online-row"}>
      <div className="online-tools">
        <span>
          <strong>
            {namespace}:{raw}
          </strong>{" "}
          · {zh || "无译名"}
        </span>
        {add ? (
          <button disabled={busy} onClick={() => void save("add")}>
            <Icon name="plus" />
            添加
          </button>
        ) : (
          <>
            <span>
              {pref === "skip"
                ? "已屏蔽"
                : target
                  ? tagNames[target.namespace] + " · " + target.name
                  : "未对照"}{" "}
              · 遇到 {encounters} 次
            </span>
            <button disabled={busy} onClick={() => edit(!editing)}>
              <Icon name={editing ? "close" : "edit"} />
              {editing ? "取消" : "改对应"}
            </button>
            <button
              disabled={busy}
              className={pref === "skip" ? "term-restore" : "term-block"}
              aria-label="不导入"
              title={pref === "skip" ? "恢复导入" : "屏蔽此原词"}
              aria-pressed={pref === "skip"}
              onClick={() => void save(pref === "skip" ? "clear" : "skip")}
            >
              <Icon name={pref === "skip" ? "eye" : "block"} />
              {pref === "skip" ? "恢复导入" : "不导入"}
            </button>
            <button
              disabled={busy}
              aria-pressed={pref === "favorite"}
              onClick={() =>
                void save(pref === "favorite" ? "clear" : "favorite")
              }
            >
              <Icon name="star" />
              常用
            </button>
          </>
        )}
      </div>
      {editing && (
        <Editor
          row={row}
          disabled={busy}
          save={(name, ns) => void save("map", name, ns)}
        />
      )}
    </div>
  );
}

function Editor({
  row,
  disabled,
  save,
}: {
  row: OnlineTag;
  disabled: boolean;
  save: (name: string, ns: TagNamespace | null) => void;
}) {
  const [name, setName] = useState(row.target?.name ?? "");
  const [ns, setNs] = useState<TagNamespace | null>(
    row.target?.namespace ?? null,
  );
  const id = useId();
  const load = useCallback(
    () =>
      commands.tagsList({
        namespace: ns,
        prefix: name.trim() || null,
        limit: 20,
      }),
    [ns, name],
  );
  const options = useResource(load);
  return (
    <form
      className="online-tools"
      onSubmit={(e) => {
        e.preventDefault();
        save(name.trim(), ns);
      }}
    >
      <select
        aria-label="对应命名空间"
        value={ns ?? ""}
        onChange={(e) => setNs((e.target.value || null) as TagNamespace | null)}
      >
        <option value="">自动归类</option>
        {namespaces.map((n) => (
          <option key={n} value={n}>
            {tagNames[n]}
          </option>
        ))}
      </select>
      <input
        aria-label="对应 Tag 名"
        placeholder="选择已有 Tag 或输入新名字"
        list={id}
        value={name}
        onChange={(e) => {
          const text = e.target.value;
          const chosen = options.value?.find(
            (t) => tagNames[t.namespace] + ":" + t.name === text,
          );
          if (chosen) setNs(chosen.namespace);
          setName(chosen?.name ?? text);
        }}
      />
      <datalist id={id}>
        {options.value?.map((t) => (
          <option key={t.id} value={tagNames[t.namespace] + ":" + t.name} />
        ))}
      </datalist>
      <button disabled={disabled || !name.trim()}>
        <Icon name="save" />
        保存对应
      </button>
    </form>
  );
}
