import { useState } from "react";
import { ConfirmDialog, Modal } from "../../components/Feedback";
import {
  commands,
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

function RenameTag({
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

  async function rename(mergeInto?: TagDto) {
    setBusy(true);
    try {
      if (mergeInto) {
        setTarget(undefined);
        await commands.tagsMerge({
          fromTagId: source.tag.id,
          toTagId: mergeInto.id,
        });
      } else {
        const trimmed = name.trim();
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
        title="合并标签"
        message={mergeMessage(source, target)}
        action="合并"
        onCancel={() => setTarget(undefined)}
        onConfirm={() => void rename(target)}
      />
    );
  }

  return (
    <Modal
      title="改名"
      className="tag-settings-dialog"
      onClose={() => {
        if (!busy) close();
      }}
    >
      <h3>改名</h3>
      <p>{tagLabel(source.tag)}</p>
      <p className="tag-settings-hint">
        同一命名空间内已有同名标签时，会合并到该标签。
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
          新标签名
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
      notify(`已合并标签，影响 ${count} 件作品`);
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="tag-settings-panel">
      <h3>已有标签</h3>
      <TagResults
        revision={revision}
        render={(item) => (
          <>
            <div className="tag-settings-item">
              <strong>{tagLabel(item.tag)}</strong>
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
                aria-label={`改名 ${item.tag.name}`}
                onClick={() => setRename(item)}
              >
                改名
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
        <RenameTag
          source={rename}
          close={() => setRename(undefined)}
          changed={changed}
        />
      )}
      {choice && (
        <Modal
          title="选择要合并到的标签"
          className="tag-settings-dialog tag-merge-dialog"
          onClose={() => setChoice(undefined)}
        >
          <h3>选择要合并到的标签</h3>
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
          title="合并标签"
          message={mergeMessage(confirm.source, confirm.target)}
          action="合并"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => void merge(confirm)}
        />
      )}
    </section>
  );
}
