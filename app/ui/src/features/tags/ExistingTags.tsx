import type { PrepareRemoval } from "../library/useLibraryFilters";
import { useEffect, useMemo, useRef, useState } from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  type TagAliasDto,
  type TagDto,
  type TagNamespace,
  type TagUsageDto,
} from "../../ipc";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";
import { useResource } from "../../state/useResource";
import { AliasEditor } from "./AliasEditor";
import { useTagInputGuard } from "./useTagInputGuard";
import { useAliasActions } from "./useAliasActions";
import { useTagChange } from "./useTagChange";
import { TagWorkCount } from "./TagWorkCount";
import { usePageState } from "../../state/pageMemory";
import { CandidateName, candidateKey, MatchHint } from "./CandidateNames";
import { LocalMappings, type RawDraft } from "./LocalMappings";
import type { BlockWrites } from "./BlockWrites";
import { DeleteTag } from "./DeleteTag";
import { TagResults } from "./TagResults";

function tagLabel(tag: TagDto) {
  return `${tagNames[tag.namespace]}：${displayTagName(tag.namespace, tag.name)}`;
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
  const aliasActions = useAliasActions(changed);
  const rename = useTagChange(libraryUid, () => {
    changed();
    close();
  });
  const busy = aliasActions.busy || rename.busy;

  function cancel() {
    if (!rename.busy && aliasActions.cancel()) close();
  }

  const [aliases, setAliases] = useState(source.aliases);
  const [pattern, setPattern] = useState("");
  const conflict = aliasActions.problem;
  const aliasField = useRef<HTMLInputElement>(null);
  const resume = useRef(false);
  useEffect(() => {
    if (!resume.current || busy) return;
    resume.current = false;
    const active = document.activeElement;
    if (active === document.body || aliasField.current?.form?.contains(active))
      aliasField.current?.focus();
  }, [aliases, busy, conflict]);
  const ip = source.ipNames;
  const official = ip
    ? [
        [ip.zh === ip.ja ? "中 / 日" : "中", ip.zh],
        ["英", ip.en],
        ...(ip.zh === ip.ja ? [] : [["日", ip.ja]]),
      ]
    : [];
  const title = "名字 — " + tagLabel(source.tag);
  function editAlias(remove?: TagAliasDto) {
    resume.current = true;
    if (remove) {
      aliasActions.remove(remove, () =>
        setAliases(aliases.filter((a) => a.id !== remove.id)),
      );
    } else {
      aliasActions.save(
        {
          id: null,
          namespace: source.tag.namespace,
          name: source.tag.name,
          pattern: pattern.trim(),
        },
        source.tag,
        undefined,
        (alias) => {
          setAliases([...aliases, alias]);
          setPattern("");
        },
      );
    }
  }

  function row(value: string, language?: string, alias?: TagAliasDto) {
    return (
      <div
        key={language ?? alias?.id}
        style={{ display: "flex", gap: 8, alignItems: "center" }}
      >
        {language && <small className="muted">{language}</small>}
        <span style={{ flex: 1 }}>
          {alias ? value : displayTagName(source.tag.namespace, value)}
        </span>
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
    <Modal title={title} className="tag-settings-dialog" onClose={cancel}>
      <h3>{title}</h3>
      <div>
        显示名{" "}
        <strong>{displayTagName(source.tag.namespace, source.tag.name)}</strong>
      </div>
      {ip && (
        <>
          <strong>官方名字</strong>
          {official.map(([language, value]) => row(value, language))}
        </>
      )}
      <strong>模糊关键词</strong>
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
          ref={aliasField}
          aria-label="模糊关键词"
          placeholder="输入新名字或缩写…"
          disabled={busy}
          value={pattern}
          onChange={(e) => {
            setPattern(e.target.value);
            aliasActions.clearProblem();
          }}
        />
        <button disabled={busy || !pattern.trim()}>增加模糊关键词</button>
      </form>
      {aliasActions.status && <p role="status">{aliasActions.status}</p>}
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
          <button
            type="button"
            disabled={rename.busy || aliasActions.writing}
            onClick={cancel}
          >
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
  writes,
  refreshSuggestions,
  openNameView,
  prepareRemoval,
  onFilterTag,
  aliases,
  revision,
  changed,
}: {
  writes: BlockWrites;
  refreshSuggestions: () => void;
  onFilterTag: (tag: TagDto) => void;
  openNameView: (view: "名称对照表" | "别名", query?: string) => void;
  prepareRemoval?: PrepareRemoval;
  aliases?: TagAliasDto[];
  revision: number;
  changed: () => void;
}) {
  const [expanded, setExpanded] = usePageState("expandedTag", undefined);
  const [draft, setDraft] = useState<RawDraft>();
  const [aliasTarget, setAliasTarget] = useState<TagDto>();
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

  // 规范名没有目标分类。展示只复用已有的直接规则，不猜测缺失或歧义的分类。
  const byPattern = useMemo(() => {
    const rules = new Map<string, TagAliasDto | null>();
    for (const entry of aliases ?? []) {
      const key = normalizeTag(entry.pattern);
      rules.set(key, rules.has(key) ? null : entry);
    }
    return rules;
  }, [aliases]);

  function mergeHint(source: TagUsageDto) {
    const name = source.aliasOf;
    if (name === null) return null;
    const rule = byPattern.get(normalizeTag(source.tag.name));
    const target =
      rule?.namespace &&
      rule.name &&
      normalizeTag(rule.name) === normalizeTag(name)
        ? displayTagName(rule.namespace, name)
        : name;
    return (
      <span className="tag-merge-hint" title={target}>
        可以合并到 {target}
      </span>
    );
  }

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

  const [rules, setRules] = useState(false);
  const guard = useTagInputGuard();
  return (
    <section className="tag-list-panel" {...guard}>
      {status.error && <button onClick={status.reload}>重试读取资料库</button>}
      <TagResults
        secondary={
          <div
            className="rule-tools"
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setRules(false);
                e.currentTarget.querySelector("button")?.focus();
              }
            }}
          >
            <button aria-expanded={rules} onClick={() => setRules(!rules)}>
              更多规则
              <Icon name="chevron" />
            </button>
            {rules && (
              <>
                <button
                  title="管理次级 Tag，含待指定和已屏蔽的原词"
                  onClick={() => openNameView("名称对照表")}
                >
                  次级 Tag
                </button>
                <button
                  title="管理全部模糊关键词，含忽略规则"
                  onClick={() => openNameView("别名")}
                >
                  模糊关键词
                </button>
              </>
            )}
          </div>
        }
        revision={revision}
        expandedRow={(candidate) =>
          expanded?.key === candidateKey(candidate.usage.tag) && (
            <tr className="formal-detail">
              <td colSpan={4}>
                <LocalMappings
                  writes={writes}
                  revision={revision}
                  refreshSuggestions={refreshSuggestions}
                  onFilterTag={onFilterTag}
                  changed={changed}
                  detail={{
                    candidate,
                    draft,
                    setDraft,
                    openNameView,
                    addAlias: () => setAliasTarget(candidate.usage.tag),
                  }}
                />
              </td>
            </tr>
          )
        }
        render={(item, candidate) => (
          <>
            <td>
              <TagWorkCount
                tag={item.tag}
                count={item.works}
                onFilterTag={onFilterTag}
              />
            </td>
            <td>{tagNames[item.tag.namespace]}</td>
            <td className="formal-cell">
              <div className="formal-heading">
                {candidate && (
                  <CandidateName
                    candidate={candidate}
                    expanded={expanded?.key === candidateKey(item.tag)}
                    toggle={() => {
                      setDraft(undefined);
                      setExpanded(
                        expanded?.key === candidateKey(item.tag)
                          ? undefined
                          : { id: item.tag.id, key: candidateKey(item.tag) },
                      );
                    }}
                  />
                )}
                <button
                  type="button"
                  disabled={busy}
                  title="修改标签名称"
                  aria-label={`改名 ${displayTagName(item.tag.namespace, item.tag.name)}`}
                  onClick={() => setRename(item)}
                >
                  <Icon name="edit" />
                </button>
              </div>
            </td>
            <td className="formal-actions">
              {candidate && <MatchHint candidate={candidate} />}
              {mergeHint(item)}
              <div className="tag-settings-buttons">
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`合并到… ${displayTagName(item.tag.namespace, item.tag.name)}`}
                  onClick={() => setChoice({ source: item })}
                >
                  <Icon name="arrow" />
                  合并到…
                </button>
                {candidate && prepareRemoval && (
                  <DeleteTag
                    candidate={candidate}
                    disabled={busy}
                    prepareRemoval={prepareRemoval}
                    changed={() => {
                      setExpanded(undefined);
                      changed();
                    }}
                  />
                )}

                {item.aliasOf !== null && (
                  <button
                    type="button"
                    disabled={busy}
                    aria-label={`合并 ${displayTagName(item.tag.namespace, item.tag.name)}`}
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
      {aliasTarget && (
        <AliasEditor
          target={aliasTarget}
          revision={revision}
          close={() => setAliasTarget(undefined)}
          changed={changed}
        />
      )}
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
