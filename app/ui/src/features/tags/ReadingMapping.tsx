import { useLayoutEffect, useRef, useState } from "react";
import { Modal } from "../../components/Feedback";
import { commands, type LocalMapping } from "../../ipc";
import { boundLibrary, isFrozen, waitForThaw } from "../../ipc/desktop";
import { useFeedback } from "../../state/feedback";
import { trackWrite } from "../../state/pendingWrites";
import { useResource } from "../../state/useResource";
import { MappingEditor, termKey } from "./LocalMappings";
import { invalidatePreview } from "./PreviewSession";
import { RuleConfirm, rulePreference } from "./RuleConfirm";

async function loadVocabulary() {
  const { libraryUid } = await commands.localImportStatus();
  return { libraryUid, ...(await commands.localVocabulary({ libraryUid })) };
}

type MappingProps = {
  rawTag: string;
  close: () => void;
  changed: () => void;
};
type Plan = {
  entry: LocalMapping;
  snapshot: Awaited<ReturnType<typeof loadVocabulary>>;
};

/** 在作品内指定本库次级 Tag。确认前冻结词表修订和受影响的任务，不顺带采纳。 */
export function ReadingMapping(props: MappingProps) {
  return <MappingFlow key={props.rawTag} {...props} />;
}

function MappingFlow({ rawTag, close, changed }: MappingProps) {
  const { report, notify } = useFeedback();
  const [pending, setPending] = useState<Plan>();
  const [draft, setDraft] = useState<LocalMapping>();
  const [busy, setBusy] = useState(false);
  const [attempt, reload] = useState(0);
  const active = useRef(false);
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  async function save(cancelBatchIds: number[]) {
    if (!pending || busy || isFrozen()) return;
    const context = boundLibrary();
    setBusy(true);
    try {
      await trackWrite(
        commands.localMappingSave({
          libraryUid: pending.snapshot.libraryUid,
          revision: pending.snapshot.revision,
          changes: [pending.entry],
          cancelBatchIds,
        }),
      );
      if (isFrozen() && !(await waitForThaw())) return;
      if (!active.current || context !== boundLibrary()) return;
      invalidatePreview();
      notify("已更新本库次级 Tag，未添加到作品");
      changed();
    } catch (error) {
      if (isFrozen() && !(await waitForThaw())) return;
      if (!active.current || context !== boundLibrary()) return;
      report(error);
      setDraft(pending.entry);
      setPending(undefined);
      reload((value) => value + 1);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal
      title="修改次级 Tag"
      className="tag-settings-dialog reading-mapping"
      onClose={() => {
        if (busy) return;
        if (pending) setPending(undefined);
        else close();
      }}
    >
      <h2>修改次级 Tag</h2>
      {rawTag === "[路径已隐藏]" ? (
        <>
          <p>无法核对原词，不能指定次级 Tag。</p>
          <div className="dialog-actions">
            <button onClick={close}>关闭</button>
          </div>
        </>
      ) : (
        <Vocabulary
          key={attempt}
          rawTag={rawTag}
          draft={draft}
          close={close}
          busy={busy}
          retry={() => reload((value) => value + 1)}
          confirm={setPending}
        />
      )}
      {pending && (
        <RuleConfirm
          libraryUid={pending.snapshot.libraryUid}
          changes={[pending.entry]}
          cancellableBatchIds={pending.snapshot.cancellableBatchIds}
          onCancel={() => setPending(undefined)}
          busy={busy}
          onConfirm={(ids) => void save(ids)}
          message="仅影响本库后续阅读和导入。保留已有标签和本作否决，不自动添加到作品。"
        />
      )}
    </Modal>
  );
}

// 读取、失败与编辑共用同一个原生 dialog，重查词表只替换内容。
function Vocabulary({
  rawTag,
  draft,
  close,
  busy,
  retry,
  confirm,
}: {
  rawTag: string;
  draft?: LocalMapping;
  close: () => void;
  busy: boolean;
  retry: () => void;
  confirm: (plan: Plan) => void;
}) {
  const list = useResource(loadVocabulary);
  const snapshot = list.value;
  const [source, word] = termKey(rawTag);
  const row = snapshot?.rows.find((term) => {
    const [s, w] = termKey(term.rawTag);
    return source === s && word === w;
  });
  if (!snapshot || row?.status === "blocked") {
    return (
      <>
        <p>
          原词 · <strong>{rawTag}</strong>
        </p>
        <p role="status" className="reading-mapping-status">
          {list.error
            ? "读取本库次级 Tag 失败。"
            : snapshot
              ? "此词当前不能指定次级 Tag，请到 Tag 管理核对本库规则。"
              : "正在核对本库次级 Tag…"}
        </p>
        <div className="dialog-actions">
          <button onClick={close}>关闭</button>
          {list.error && <button onClick={retry}>重试读取次级 Tag 表</button>}
        </div>
      </>
    );
  }
  return (
    <MappingEditor
      inline
      direct={
        rulePreference(snapshot.libraryUid, "map", snapshot.cancellableBatchIds)
          .skip
      }
      entry={
        draft ?? {
          rawTag,
          action: "map",
          namespace: row?.namespace ?? null,
          name: row?.name ?? null,
        }
      }
      close={close}
      busy={busy}
      save={(entry) => confirm({ entry, snapshot })}
    />
  );
}
