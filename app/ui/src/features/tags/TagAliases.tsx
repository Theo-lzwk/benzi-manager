import { useEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../components/Feedback";
import type { TagAliasDto } from "../../ipc";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { usePageState } from "../../state/pageMemory";
import { displayTagName, tagNames, normalizeTag } from "../detail/tagNames";
import { AliasEditor } from "./AliasEditor";
import { useTagInputGuard } from "./useTagInputGuard";
import { useAliasActions } from "./useAliasActions";

export function TagAliases({
  aliases,
  failed,
  reload,
  changed,
}: {
  aliases?: TagAliasDto[];
  failed: boolean;
  reload: () => void;
  changed: () => void;
}) {
  const [query, setQuery] = usePageState("aliasQuery", "");
  const [exact, setExact] = usePageState("aliasExact", false);
  const needle = normalizeTag(query);
  const visible = aliases?.filter((alias) =>
    exact
      ? alias.pattern === query
      : !needle ||
        [
          alias.pattern,
          alias.name,
          alias.namespace ? tagNames[alias.namespace] : "忽略",
        ].some((value) => value && normalizeTag(value).includes(needle)),
  );
  const [editor, setEditor] = useState<TagAliasDto | "new">();
  const [removing, setRemoving] = useState<TagAliasDto>();
  const { notify } = useFeedback();
  const { busy, writing, remove, problem, clearProblem, cancel, status } =
    useAliasActions(changed);

  const guard = useTagInputGuard();
  const add = useRef<HTMLButtonElement>(null);
  const removed = useRef<number | null>(null);
  useEffect(() => {
    if (
      removed.current === null ||
      aliases?.some((row) => row.id === removed.current)
    )
      return;
    removed.current = null;
    if (document.activeElement === document.body) add.current?.focus();
  }, [aliases]);
  return (
    <section className="tag-list-panel" {...guard}>
      <div className="tag-settings-heading">
        <h3>本库模糊关键词</h3>
        <input
          aria-label="查找模糊关键词或目标"
          type="search"
          placeholder="模糊关键词、目标或忽略"
          value={query}
          disabled={busy}
          onChange={(event) => {
            setExact(false);
            setQuery(event.target.value);
          }}
        />
        <button
          ref={add}
          type="button"
          disabled={busy}
          onClick={() => setEditor("new")}
        >
          <Icon name="plus" />
          增加模糊关键词
        </button>
      </div>
      <p className="tag-settings-hint">
        模糊关键词用于搜索，也会影响本库的标签建议和导入。忽略规则会跳过对应写法。
      </p>
      {exact && (
        <p className="tag-settings-hint">
          仅显示对应的模糊关键词。修改搜索词可查找其他写法。
        </p>
      )}
      {failed && (
        <button type="button" onClick={reload}>
          重试读取模糊关键词
        </button>
      )}
      {!failed && aliases === undefined && (
        <p role="status">正在读取模糊关键词…</p>
      )}
      {aliases?.length === 0 && (
        <p className="tag-settings-hint">还没有模糊关键词</p>
      )}
      {!!aliases?.length && !visible?.length && (
        <p role="status">没有符合条件的模糊关键词</p>
      )}
      {!!visible?.length && (
        <table className="tag-table tag-aliases" aria-label="模糊关键词">
          <thead>
            <tr>
              <th scope="col">分类</th>
              <th scope="col">模糊关键词</th>
              <th scope="col" aria-label="对应">
                →
              </th>
              <th scope="col">显示名称</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((alias) => (
              <tr key={alias.id}>
                <td>
                  {alias.namespace === null ? "—" : tagNames[alias.namespace]}
                </td>
                <td>{alias.pattern}</td>
                <td className="muted">→</td>
                <td>
                  {alias.namespace === null ? (
                    <span className="alias-ignored muted">
                      <Icon name="eyeOff" />
                      忽略
                    </span>
                  ) : (
                    <strong>
                      {alias.name &&
                        displayTagName(alias.namespace, alias.name)}
                    </strong>
                  )}
                </td>
                <td>
                  <div className="tag-settings-buttons">
                    <button
                      type="button"
                      disabled={busy}
                      title="修改模糊关键词"
                      aria-label={`修改模糊关键词 ${alias.pattern}`}
                      onClick={() => setEditor(alias)}
                    >
                      <Icon name="edit" />
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      title="删除模糊关键词"
                      aria-label={`删除模糊关键词 ${alias.pattern}`}
                      onClick={() => {
                        clearProblem();
                        setRemoving(alias);
                      }}
                    >
                      <Icon name="trash" />
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {editor && (
        <AliasEditor
          original={editor === "new" ? undefined : editor}
          close={() => setEditor(undefined)}
          reload={reload}
          changed={changed}
        />
      )}
      {removing && (
        <ConfirmDialog
          title="删除模糊关键词"
          busy={writing}
          message={
            <>
              删除模糊关键词「{removing.pattern}」？
              {status && <p role="status">{status}</p>}
              {problem && (
                <p role="alert" className="text-danger">
                  {problem}
                </p>
              )}
            </>
          }
          action={busy && !writing ? "核对中…" : "删除"}
          onCancel={() => {
            if (!cancel()) return;
            if (problem) reload();
            setRemoving(undefined);
          }}
          onConfirm={() =>
            remove(removing, () => {
              removed.current = removing.id;
              setRemoving(undefined);
              notify("已排队重新识别 Tag");
            })
          }
        />
      )}
    </section>
  );
}
