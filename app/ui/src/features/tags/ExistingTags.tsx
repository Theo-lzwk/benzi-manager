import { useState } from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type TagAliasDto,
  type TagDto,
  type TagNamespace,
  type TagUsageDto,
} from "../../ipc";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { normalizeTag, tagNames } from "../detail/tagNames";
import { useResource } from "../../state/useResource";
import { useTagChange } from "./useTagChange";
import { TagWorkCount } from "./TagWorkCount";
import { TagResults } from "./TagResults";

function tagLabel(tag: TagDto) {
  return `${tagNames[tag.namespace]}：${tag.name}`;
}

async function mergeTargets(
  source: TagUsageDto,
  name: string,
  namespace: TagNamespace | null,
) {
  const normalized = normalizeTag(name);
  const tags = await commands.tagsList({ namespace, prefix: name, limit: 50 });
  return tags.filter(
    (tag) => tag.id !== source.tag.id && normalizeTag(tag.name) === normalized,
  );
}

function TagNames({
  source,
  libraryUid,
  close,
  changed,
}: {
  source: TagUsageDto;
  libraryUid: string;
  close: () => void;
  changed: () => void;
}) {
  const [name, setName] = useState(source.tag.name);
  const [aliasBusy, setBusy] = useState(false);
  const rename = useTagChange(libraryUid, () => {
    changed();
    close();
  });
  const busy = aliasBusy || rename.busy;
  const { report } = useFeedback();

  const [aliases, setAliases] = useState(source.aliases);
  const [pattern, setPattern] = useState("");
  const [conflict, setConflict] = useState("");
  const ip = source.ipNames;
  const official = ip
    ? [
        [ip.zh === ip.ja ? "中 / 日" : "中", ip.zh],
        ["英", ip.en],
        ...(ip.zh === ip.ja ? [] : [["日", ip.ja]]),
      ]
    : [];
  const title = "名字 — " + tagLabel(source.tag);
  async function editAlias(remove?: TagAliasDto) {
    setBusy(true);
    setConflict("");
    try {
      if (remove) {
        await commands.tagAliasesDelete({ id: remove.id });
        setAliases(aliases.filter((a) => a.id !== remove.id));
      } else {
        const alias = await commands.tagAliasesUpsert({
          id: null,
          namespace: source.tag.namespace,
          name: source.tag.name,
          pattern: pattern.trim(),
        });
        setAliases([...aliases, alias]);
        setPattern("");
      }
      changed();
    } catch (error) {
      const problem = toIpcError(error);
      if (problem.code === "conflict")
        setConflict(problem.detail ?? problem.message);
      else report(error);
    } finally {
      setBusy(false);
    }
  }

  function row(value: string, language?: string, alias?: TagAliasDto) {
    return (
      <div
        key={language ?? alias?.id}
        style={{ display: "flex", gap: 8, alignItems: "center" }}
      >
        {language && <small className="muted">{language}</small>}
        <span style={{ flex: 1 }}>{value}</span>
        {value !== source.tag.name && (
          <button
            disabled={busy}
            onClick={() =>
              void rename.change(source.tag, { ...source.tag, name: value })
            }
          >
            <Icon name="tag" />
            设为显示名
          </button>
        )}
        {alias && (
          <button disabled={busy} onClick={() => void editAlias(alias)}>
            <Icon name="trash" />
            删除
          </button>
        )}
      </div>
    );
  }

  return (
    <Modal
      title={title}
      className="tag-settings-dialog"
      onClose={() => {
        if (!busy) close();
      }}
    >
      <h3>{title}</h3>
      <div>
        显示名 <strong>{source.tag.name}</strong>
      </div>
      {ip && (
        <>
          <strong>官方名字</strong>
          {official.map(([language, value]) => row(value, language))}
        </>
      )}
      <strong>其他名字</strong>
      {aliases
        .filter(
          (a) =>
            !official.some(
              ([, value]) => normalizeTag(value) === normalizeTag(a.pattern),
            ),
        )
        .map((a) => row(a.pattern, undefined, a))}
      <form
        style={{ display: "flex", gap: 8 }}
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && pattern.trim()) void editAlias();
        }}
      >
        <input
          style={{ minWidth: 0, flex: 1 }}
          aria-label="新名字或缩写"
          placeholder="输入新名字或缩写…"
          disabled={busy}
          value={pattern}
          onChange={(e) => {
            setPattern(e.target.value);
            setConflict("");
          }}
        />
        <button disabled={busy || !pattern.trim()}>添加</button>
      </form>
      {conflict && <p role="alert">{conflict}</p>}
      <p className="tag-settings-hint">
        将同步更新 {source.works} 部作品和关联的原名称。同分类已有同名 Tag
        时，需确认合并。
      </p>
      <form
        className="tag-settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (name.trim() && name.trim() !== source.tag.name && !busy)
            void rename.change(source.tag, { ...source.tag, name });
        }}
      >
        <label>
          改显示名为
          <input
            autoFocus
            required
            disabled={busy}
            value={name}
            onChange={({ currentTarget }) => setName(currentTarget.value)}
          />
        </label>
        <div className="dialog-actions">
          <button type="button" disabled={busy} onClick={close}>
            取消
          </button>
          <button
            type="submit"
            className="primary"
            disabled={busy || !name.trim() || name.trim() === source.tag.name}
          >
            保存
          </button>
        </div>
      </form>
      {rename.dialog}
    </Modal>
  );
}

export function ExistingTags({
  onFilterTag,
  aliases,
  revision,
  changed,
}: {
  onFilterTag: (tag: TagDto) => void;
  aliases?: TagAliasDto[];
  revision: number;
  changed: () => void;
}) {
  const [rename, setRename] = useState<TagUsageDto>();
  const [choice, setChoice] = useState<{
    source: TagUsageDto;
    query?: string;
  }>();
  const status = useResource(commands.localImportStatus);
  const merge = useTagChange(status.value?.libraryUid, changed);
  const [looking, setBusy] = useState(false);
  const busy = looking || merge.busy || !status.value;
  const { report } = useFeedback();

  async function suggestMerge(source: TagUsageDto, name: string) {
    setBusy(true);
    try {
      const normalized = normalizeTag(name);
      const alias = aliases?.find(
        (item) =>
          normalizeTag(item.pattern) === normalizeTag(source.tag.name) &&
          item.name !== null &&
          normalizeTag(item.name) === normalized,
      );
      // 规范名未附带命名空间，只有直接匹配的用户别名能确定目标范围。
      if (!alias?.namespace) {
        setChoice({ source, query: name });
        return;
      }
      const candidates = await mergeTargets(source, name, alias.namespace);
      if (candidates.length === 1)
        await merge.change(source.tag, candidates[0], candidates[0].id);
      else setChoice({ source, query: name });
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="tag-list-panel">
      {status.error && <button onClick={status.reload}>重试读取资料库</button>}
      <TagResults
        revision={revision}
        render={(item) => (
          <>
            <td>
              <TagWorkCount
                tag={item.tag}
                count={item.works}
                onFilterTag={onFilterTag}
              />
            </td>
            <td>{tagNames[item.tag.namespace]}</td>
            <td>
              <strong>{item.tag.name}</strong>
              {item.otherNames.length > 0 && (
                <span
                  className="tag-settings-hint"
                  title={item.otherNames.join(" · ")}
                >
                  {item.otherNames.slice(0, 4).join(" · ")}
                  {item.otherNames.length > 4 &&
                    " 等 " + item.otherNames.length + " 个"}
                </span>
              )}
              {item.aliasOf !== null && (
                <span className="tag-merge-hint">
                  可以合并到 {item.aliasOf}
                </span>
              )}
            </td>
            <td>
              <div className="tag-settings-buttons">
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`名字 ${item.tag.name}`}
                  onClick={() => setRename(item)}
                >
                  <Icon name="edit" />
                  名字
                </button>
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`合并到… ${item.tag.name}`}
                  onClick={() => setChoice({ source: item })}
                >
                  <Icon name="arrow" />
                  合并到…
                </button>
                {item.aliasOf !== null && (
                  <button
                    type="button"
                    disabled={busy}
                    aria-label={`合并 ${item.tag.name}`}
                    onClick={() => {
                      if (item.aliasOf !== null)
                        void suggestMerge(item, item.aliasOf);
                    }}
                  >
                    <Icon name="checkSharp" />
                    合并
                  </button>
                )}
              </div>
            </td>
          </>
        )}
      />
      {rename && status.value && (
        <TagNames
          libraryUid={status.value.libraryUid}
          source={rename}
          close={() => setRename(undefined)}
          changed={changed}
        />
      )}
      {choice && (
        <Modal
          title="选择要合并到的 Tag"
          className="tag-settings-dialog tag-merge-dialog"
          onClose={() => setChoice(undefined)}
        >
          <h3>选择要合并到的 Tag</h3>
          <p>{tagLabel(choice.source.tag)}</p>
          <TagResults
            initialQuery={choice.query}
            exclude={choice.source.tag.id}
            render={({ tag, works }) => (
              <>
                <div className="tag-settings-item">
                  <strong>{tagLabel(tag)}</strong>
                  <span className="tag-settings-hint">{works} 件作品</span>
                </div>
                <button
                  type="button"
                  aria-label={`选择 ${tagLabel(tag)}`}
                  onClick={() => {
                    setChoice(undefined);
                    void merge.change(choice.source.tag, tag, tag.id);
                  }}
                >
                  <Icon name="check" />
                  选择
                </button>
              </>
            )}
          />
          <div className="dialog-actions">
            <button type="button" onClick={() => setChoice(undefined)}>
              取消
            </button>
          </div>
        </Modal>
      )}
      {merge.dialog}
    </section>
  );
}
