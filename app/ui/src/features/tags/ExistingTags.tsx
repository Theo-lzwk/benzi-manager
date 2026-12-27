import { useState } from "react";
import { ConfirmDialog, Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type TagAliasDto,
  type TagDto,
  type TagNamespace,
  type TagUsageDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { normalizeTag, tagNames } from "../detail/tagNames";
import { TagResults } from "./TagResults";

function tagLabel(tag: TagDto) {
  return `${tagNames[tag.namespace]}：${tag.name}`;
}

function mergeMessage(source: TagUsageDto, target: TagDto) {
  return `把「${source.tag.name}」（${source.works} 件作品）合并到「${target.name}」？这一步不能撤销。`;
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
  close,
  changed,
}: {
  source: TagUsageDto;
  close: () => void;
  changed: () => void;
}) {
  const [name, setName] = useState(source.tag.name);
  const [busy, setBusy] = useState(false);
  const [target, setTarget] = useState<TagDto>();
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
          <button disabled={busy} onClick={() => void rename(undefined, value)}>
            设为显示名
          </button>
        )}
        {alias && (
          <button disabled={busy} onClick={() => void editAlias(alias)}>
            删除
          </button>
        )}
      </div>
    );
  }

  async function rename(mergeInto?: TagDto, next = name) {
    setBusy(true);
    try {
      if (mergeInto) {
        setTarget(undefined);
        await commands.tagsMerge({
          fromTagId: source.tag.id,
          toTagId: mergeInto.id,
        });
      } else {
        const trimmed = next.trim();
        const [existing] = await mergeTargets(
          source,
          trimmed,
          source.tag.namespace,
        );
        if (existing) {
          setTarget(existing);
          return;
        }
        await commands.tagsRename({ tagId: source.tag.id, name: trimmed });
      }
      changed();
      close();
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  if (target) {
    return (
      <ConfirmDialog
        title="合并 Tag"
        message={mergeMessage(source, target)}
        action="合并"
        onCancel={() => setTarget(undefined)}
        onConfirm={() => void rename(target)}
      />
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
        同一命名空间内已有同名 Tag 时，会合并到该 Tag。
      </p>
      <form
        className="tag-settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (name.trim() && name.trim() !== source.tag.name && !busy)
            void rename();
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
  const [confirm, setConfirm] = useState<{
    source: TagUsageDto;
    target: TagDto;
  }>();
  const [busy, setBusy] = useState(false);
  const { notify, report } = useFeedback();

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
        setConfirm({ source, target: candidates[0] });
      else setChoice({ source, query: name });
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  async function merge({ source, target }: NonNullable<typeof confirm>) {
    setConfirm(undefined);
    setBusy(true);
    try {
      const count = await commands.tagsMerge({
        fromTagId: source.tag.id,
        toTagId: target.id,
      });
      changed();
      notify(`已合并 Tag，影响 ${count} 件作品`);
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="tag-settings-panel">
      <h3>已有 Tag</h3>
      <TagResults
        revision={revision}
        render={(item) => (
          <>
            <div className="tag-settings-item">
              <strong>{tagLabel(item.tag)}</strong>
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
              <button
                type="button"
                className="library-link"
                onClick={() => onFilterTag(item.tag)}
              >
                {item.works} 件作品 →
              </button>
              {item.aliasOf !== null && (
                <span className="tag-merge-hint">
                  可以合并到 {item.aliasOf}
                </span>
              )}
            </div>
            <div className="tag-settings-buttons">
              <button
                type="button"
                disabled={busy}
                aria-label={`名字 ${item.tag.name}`}
                onClick={() => setRename(item)}
              >
                名字
              </button>
              <button
                type="button"
                disabled={busy}
                aria-label={`合并到… ${item.tag.name}`}
                onClick={() => setChoice({ source: item })}
              >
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
                  合并
                </button>
              )}
            </div>
          </>
        )}
      />
      {rename && (
        <TagNames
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
                    setConfirm({ source: choice.source, target: tag });
                  }}
                >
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
      {confirm && (
        <ConfirmDialog
          title="合并 Tag"
          message={mergeMessage(confirm.source, confirm.target)}
          action="合并"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => void merge(confirm)}
        />
      )}
    </section>
  );
}
