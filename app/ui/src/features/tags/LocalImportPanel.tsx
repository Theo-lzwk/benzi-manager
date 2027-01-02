import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { ConfirmDialog } from "../../components/Feedback";
import { SettingsSwitch } from "../../components/SettingsCards";
import {
  commands,
  toIpcError,
  type LocalImportCommand,
  type LocalImportSelection,
  type LocalImportDiscovery,
  type LocalMapping,
  type WorkId,
  type LocalImportStatus,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { scheduleRuleRead } from "./ReadingBlockActions";
import { useResource } from "../../state/useResource";
import { normalizeTag } from "../detail/tagNames";
import { BatchRow } from "./LocalImportResults";
import { SampleResults } from "./SampleResults";
import { ImportScope, Checking } from "./ImportScope";
import { ImportRules, type Draft, categories, presetName } from "./ImportRules";
import {
  invalidatePreview,
  beginCheck,
  cancelCheck,
  usePreviewSession,
  previewStamp,
  type Preview,
} from "./PreviewSession";
import { useTagInputGuard } from "./useTagInputGuard";
import "./localImport.css";

// 后端用同一 blocked 动作表达原词规则、别名忽略、单部否决。
// 只区分显示信息，不改原词、确认凭据或导入范围。
async function describeBlocked(
  result: LocalImportDiscovery,
  libraryUid: string,
  mappings?: LocalMapping[],
) {
  const works = [...result.sample.works, ...result.issues];
  if (
    !works.some((w) =>
      w.tags.some((t) => t.action === "blocked" || t.action === "excluded"),
    )
  )
    return result;
  const rules = mappings ?? (await commands.localMappingList({ libraryUid }));
  function key(raw: string) {
    const colon = raw.indexOf(":");
    return colon < 0
      ? normalizeTag(raw)
      : normalizeTag(raw.slice(0, colon)) +
          ":" +
          normalizeTag(raw.slice(colon + 1));
  }
  const blocks = new Map(
    rules.filter((m) => m.action === "block").map((m) => [key(m.rawTag), m]),
  );
  function label(work: LocalImportDiscovery["issues"][number]) {
    return {
      ...work,
      tags: work.tags.map((t) => {
        if (t.action !== "blocked" && t.action !== "excluded") return t;
        const rule = blocks.get(key(t.rawTag));
        // 本次排除可能覆盖动作名，仍需显示长期屏蔽和已保存的译名。
        if (rule && (t.reason === "blocked" || t.action === "excluded"))
          return {
            ...t,
            action: "blocked",
            reason: "blocked",
            name: rule.name ?? t.name,
            namespace: rule.namespace ?? t.namespace,
          };
        if (t.action === "excluded") return t;
        if (t.reason === "blocked")
          return { ...t, action: "alias_ignored", reason: "alias_ignored" };
        return { ...t, action: "rejected" };
      }),
    };
  }
  return {
    ...result,
    sample: { ...result.sample, works: result.sample.works.map(label) },
    issues: result.issues.map(label),
  };
}

type Confirmation = {
  title: string;
  message: string;
  action: string;
  danger?: boolean;
  importing?: boolean;
  run: () => Promise<void>;
};
const active = (state: string) => state === "queued" || state === "running";

type Props = {
  initialQuery?: string;
  rawRevision?: number;
  revision: number;
  changed: () => void;
  selected?: WorkId[];
  records?: boolean;
  showDictionary?: () => void;
  showRecords?: () => void;
  refreshSuggestions?: () => void;
};
export function LocalImportPanel(props: Props) {
  // 分类规则、导入确认和预览是兄弟层。保护跨越重算和关窗，批次页不发起。
  const guard = useTagInputGuard(
    ".import-preview, .import-rules, [data-preview-confirm]",
  );
  // 首读尚未完成时随原词提交重新读取。进入编辑器后交由它核对，
  // 避免重挂弹窗或重复发出导入操作。
  const [openedAt, setOpenedAt] = useState<number>();
  const initialRevision = openedAt ?? props.rawRevision ?? 0;
  const status = useResource(
    useCallback(
      async () => ({
        value: await commands.localImportStatus(),
        initialRevision,
      }),
      [initialRevision],
    ),
    0,
    scheduleRuleRead,
  );
  const initial =
    status.value?.initialRevision === initialRevision
      ? status.value.value
      : undefined;
  if (initial && openedAt === undefined) setOpenedAt(initialRevision);
  return (
    <section
      className="tag-settings-panel local-import"
      aria-label="本地元数据"
      {...guard}
    >
      {initial ? (
        <Editor
          key={JSON.stringify([initial.libraryUid, props.selected])}
          initial={initial}
          initialRevision={initialRevision}
          {...props}
        />
      ) : status.error ? (
        <button type="button" onClick={status.reload}>
          重试读取本地元数据设置
        </button>
      ) : (
        <p role="status">正在读取本地元数据设置…</p>
      )}
    </section>
  );
}

function Editor({
  initialQuery,
  initial,
  initialRevision,
  rawRevision = 0,
  revision,
  changed,
  selected = [],
  records,
  showDictionary,
  showRecords,
  refreshSuggestions = () => {},
}: Props & { initial: LocalImportStatus; initialRevision?: number }) {
  const [saved, setSaved] = useState(initial);
  const { libraryUid, batches } = saved;
  const [rulesOpen, setRulesOpen] = useState(false);
  const { enabled, rules, onScan } = saved;
  const [busy, setBusy] = useState("");
  const [confirm, setConfirm] = useState<Confirmation>();
  const {
    preview: current,
    scope,
    check: job,
    checking,
    invalidated,
    replacePreview,
  } = usePreviewSession(saved, selected);
  const [opened, setOpened] = useState(false);
  const [shelf] = useState(selected.length ? selected : (scope?.shelf ?? []));
  function discard() {
    replacePreview();
    setOpened(false);
  }
  const priorRevision = useRef(revision);
  useEffect(() => {
    if (priorRevision.current !== revision) {
      priorRevision.current = revision;
      invalidatePreview();
    }
  }, [revision]);
  const { report } = useFeedback();
  // 成功信息留在对应操作旁边，避免全局通知跟随下一次确认框而遮挡操作。
  const [notice, setNotice] = useState<{
    area: "settings" | "preview" | "batches";
    text: string;
  }>();

  const running = batches.some((b) => active(b.state));
  const cancellable =
    saved.cancellableBatchIds ??
    batches
      .filter(
        (b) => active(b.state) || b.state === "paused" || b.state === "partial",
      )
      .map((b) => b.id);
  const unfinished = cancellable.length > 0;
  // 免确认原词写入未决时可以先来查看任务。回执可能改变规则和批次，
  // 核对须在原来的操作结束后进行，不打断确认，也不沿用旧轮询或初读。
  const [verified, setVerified] = useState(initialRevision);
  const [failed, setFailed] = useState(false);
  const checkingRules = verified !== rawRevision;
  const occupied = checking || !!busy || !!confirm;
  const locked = occupied || checkingRules;
  useEffect(() => {
    if (!checkingRules || occupied || failed) return;
    let current = true;
    void commands
      .localImportStatus()
      .then((next) => {
        if (!current) return;
        if (next.libraryUid !== libraryUid)
          throw Error("资料库已切换，请重新打开 Tag 管理。");
        setSaved(next);
        setVerified(rawRevision);
      })
      .catch((error) => {
        if (!current) return;
        setFailed(true);
        report(error);
      });
    return () => {
      current = false;
    };
  }, [checkingRules, occupied, failed, libraryUid, rawRevision, report]);
  const pending = useRef(false);

  // 状态请求只在本面板打开且有作业时轮询，写命令期间丢弃上一次轮询结果。
  useEffect(() => {
    if (!running || locked || opened) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      void commands
        .localImportStatus()
        .then((next) => {
          if (!cancelled && next.libraryUid === libraryUid) setSaved(next);
        })
        .catch((e) => {
          if (!cancelled) report(e);
        });
    }, 1500);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [saved, running, locked, opened, libraryUid, report]);

  async function refresh() {
    const next = await commands.localImportStatus();
    if (next.libraryUid !== libraryUid) {
      discard();
      throw Error("资料库已切换，请重新打开 Tag 管理。");
    }
    setSaved(next);
    return next;
  }
  async function valid(preview: Preview) {
    const next = await refresh();
    if (previewStamp(next) === preview.stamp) return true;
    discard();
    setNotice({ area: "preview", text: "规则或批次已变化，请重新预览。" });
    return false;
  }
  async function run(label: string, task: () => Promise<unknown>) {
    if (pending.current) return;
    pending.current = true;
    setNotice(undefined);
    setBusy(label);
    try {
      await task();
    } catch (error) {
      const failure = toIpcError(error);
      if (failure.code === "conflict" || failure.code === "invalid_argument") {
        discard();
        report({
          ...failure,
          message: ["导入", "重算", "预览"].includes(label)
            ? "范围、规则或文件已变化，请重新预览。"
            : "设置或批次状态已变化，请刷新后重试。",
        });
        await refresh().catch(report);
      } else report(error);
    } finally {
      pending.current = false;
      setBusy("");
    }
  }
  function save(next: Draft) {
    // 扫描可能在面板打开后排入新批次，不能只依赖打开时的快照。
    const mayCancel = unfinished || (saved.enabled && saved.onScan);
    const auto = categories
      .filter(([key]) => next.rules[key] === "auto")
      .map(([, label]) => label);
    const first = auto.length > 0 && !saved.autoConfirmed;
    const task = async () => {
      const applied = await commands.localImportSave({
        libraryUid,
        enabled: next.enabled,
        onScan: next.onScan,
        rules: next.rules,
        confirmAuto: first,
        revision: saved.revision,
        cancelBatchIds: cancellable,
      });
      setRulesOpen(false);
      if (
        current &&
        opened &&
        applied.enabled &&
        applied.rules.archives === saved.rules.archives
      ) {
        await updateSample(current.selection, true, applied);
        return;
      }
      setSaved(applied);
      discard();
      setNotice({
        area: "settings",
        text: applied.enabled ? "已保存本地元数据设置" : "已关闭本地元数据",
      });
    };
    if (first || mayCancel) {
      setConfirm({
        title: first ? "首次启用自动采纳" : "修改本地元数据设置",
        message: [
          first
            ? "以下分类匹配后将直接添加到作品：" +
              auto.join("、") +
              "。已屏蔽或手动移除的 Tag 会保留原决定。"
            : "",
          mayCancel
            ? "更改设置会取消尚未完成的批次，包括后台扫描新建的批次。部分失败的批次将无法重试，已导入的部分仍可撤销。"
            : "",
        ].join(""),
        action: "确认保存",
        run: task,
      });
    } else void run("保存", task);
  }
  function check(selection: LocalImportSelection, description: string) {
    if (locked || pending.current) return;
    setNotice(undefined);
    setOpened(false);
    void beginCheck(
      { selection, shelf, description },
      async (checkId, stopped) => {
        const status = await refresh();
        if (!status.enabled || stopped()) return;
        const result = await commands.localImportDiscover({
          ...selection,
          checkId,
        });
        if (stopped()) return;
        const described = await describeBlocked(result, libraryUid);
        const latest = await commands.localImportStatus();
        if (latest.libraryUid !== libraryUid || stopped()) return;
        setSaved(latest);
        if (previewStamp(latest) !== previewStamp(status)) return;
        return {
          result: described,
          selection,
          shelf,
          description,
          stamp: previewStamp(status),
          view: {
            query: initialQuery ?? "",
            filter: "",
            namespace: null,
            limit: 80,
            top: 0,
          },
        };
      },
    ).then((success) => {
      if (success) setOpened(true);
    });
  }
  function resume() {
    if (!current || opened) return;
    void run("预览", async () => {
      if (await valid(current))
        await updateSample(current.selection, false, saved, undefined, true);
    });
  }
  function recalculate(
    excludedRawTags: string[],
    changes?: LocalMapping[],
    cancelBatchIds?: number[],
  ) {
    if (!current) return;
    void run("重算", async () => {
      if (!(await valid(current))) return;
      const selection = { ...current.selection, excludedRawTags };
      const mappings = changes
        ? await commands.localMappingSave({
            libraryUid,
            changes,
            revision: saved.revision,
            cancelBatchIds,
          })
        : undefined;
      await updateSample(
        selection,
        !!changes,
        changes ? undefined : saved,
        mappings,
      );
    });
  }
  async function updateSample(
    selection: LocalImportSelection,
    changedRules: boolean,
    status?: LocalImportStatus,
    mappings?: LocalMapping[],
    resuming = false,
  ) {
    if (!current) return;
    try {
      const next = status ?? (await commands.localImportStatus());
      if (next.libraryUid !== libraryUid)
        throw Error("资料库已切换，请重新打开 Tag 管理。");
      const result = await commands.localImportRecalculate({
        selection,
        token: current.result.sample.token,
      });
      const prior = current.result.sample.works;
      if (
        result.sample.works.length !== prior.length ||
        result.sample.works.some((w, i) => w.workId !== prior[i]?.workId)
      ) {
        setSaved(next);
        discard();
        setNotice({ area: "preview", text: "样本已变化，请重新预览。" });
        return;
      }
      const described = await describeBlocked(result, libraryUid, mappings);
      setSaved(next);
      if (resuming) setOpened(true);
      replacePreview({
        ...current,
        stamp: previewStamp(next),
        result: described,
        selection,
      });
      if (changedRules)
        setNotice({
          area: "preview",
          text: "已记住规则，并按原样本重新计算。",
        });
    } catch (error) {
      discard();
      if (changedRules) await refresh().catch(report);
      if (changedRules)
        setNotice({ area: "preview", text: "规则已保存，请重新预览。" });
      throw error;
    }
  }
  function start(full: boolean) {
    if (!current) return;
    const {
      selection,
      result: { sample, validWorks },
      description,
    } = current;
    const n = full ? validWorks : sample.works.length;
    setConfirm({
      title: full ? "扩大到所选范围" : "导入抽样作品",
      importing: true,
      message:
        description +
        "。" +
        (full
          ? "样本之外的作品未经逐部预览，未见过的原词仍按分类规则处理。"
          : "") +
        "将按已保存的分类规则检查 " +
        n +
        " 部有效作品。搜索和筛选仅影响显示，隐藏的勾选项也会导入。待选项需手动采纳，自动项直接加入作品。" +
        (selection.excludedRawTags.length
          ? "本批次排除 " + selection.excludedRawTags.length + " 个原词。"
          : ""),
      action: full ? "确认扩大范围" : "确认导入",
      run: async () => {
        if (!(await valid(current))) return;
        const started = await commands.localImportExecute({
          selection,
          token: sample.token,
          full,
        });
        discard();
        setNotice({ area: "batches", text: "已创建批次 #" + started.batchId });
        showRecords?.();
        await refresh();
      },
    });
  }
  function control(batchId: number, action: LocalImportCommand) {
    const task = async () => {
      await commands.localImportControl({ libraryUid, batchId, action });
      discard();
      await refresh();
    };
    if (action === "cancel")
      setConfirm({
        title: "取消批次 #" + batchId,
        message: "停止检查后续作品。已经导入的部分可以单独撤销。",
        action: "确认取消",
        danger: true,
        run: task,
      });
    else void run("批次", task);
  }
  function undo(batchId: number) {
    void run("撤销预览", async () => {
      const args = { libraryUid, batchId };
      const counts = await commands.localImportUndo({
        ...args,
        confirm: false,
      });
      setConfirm({
        title: "撤销批次 #" + batchId,
        message:
          "预计可撤回 " +
          counts.removable +
          " 项，保留 " +
          counts.protected +
          " 项。会移除本批次来源记录，保留后续手动修改或另有来源的 Tag 和建议。",
        action: "确认撤销",
        danger: true,
        run: async () => {
          const result = await commands.localImportUndo({
            ...args,
            confirm: true,
          });
          discard();
          setNotice({
            area: "batches",
            text: `已撤回 ${result.removable} 项，保留 ${result.protected} 项`,
          });
          changed();
          await refresh();
        },
      });
    });
  }
  return (
    <>
      {checking && job && (
        <div className="tag-settings-buttons">
          <Checking label="检查" checkId={job.id} />
          <span className="tag-settings-hint">
            {job.description} ·{" "}
            {invalidated
              ? "本轮结果已失效，结束后可重新检查。"
              : "可切换页面，完成后继续预览。"}
          </span>
          <button
            disabled={job.phase === "cancelling"}
            onClick={() => void cancelCheck()}
          >
            {job.phase === "cancelling" ? "正在取消…" : "取消检查"}
          </button>
        </div>
      )}
      {job?.message && (
        <p role="status" className="tag-settings-hint">
          {job.message}
        </p>
      )}
      {checkingRules && !occupied ? (
        failed ? (
          <button onClick={() => setFailed(false)}>
            重试核对原词规则与批次
          </button>
        ) : (
          <p role="status">正在核对原词规则与批次…</p>
        )
      ) : !records ? (
        <>
          <div className="tag-settings-heading">
            <h3>本地元数据</h3>
            <div className="tag-settings-buttons">
              <button disabled={locked} onClick={() => setRulesOpen(true)}>
                自动打 Tag 规则
              </button>
              <SettingsSwitch
                label="启用本地元数据"
                checked={enabled}
                disabled={locked}
                onChange={(value) => save({ enabled: value, onScan, rules })}
              />
            </div>
          </div>
          <p className="tag-settings-hint">
            从作品附带的 ComicInfo.xml、info.json、info.txt 等文件读取
            Tag。仅在本机处理，不改动原文件。
          </p>
          <div className="import-summary">
            <strong>
              {enabled ? "已启用" : "未启用"} · {presetName(rules)}规则
            </strong>
            <span>{onScan ? "扫描时检查新增作品" : "手动检查"}</span>
            <span>{rules.archives ? "含 ZIP / CBZ" : "不检查压缩包"}</span>
          </div>
          {!enabled && (
            <p className="tag-settings-hint">
              开启后可抽样预览。
              {saved.autoConfirmed || onScan
                ? "将沿用已保存的规则。"
                : "默认仅生成待选项。"}
            </p>
          )}
          {(!current || !opened) && notice && (
            <span role="status" className="tag-settings-hint">
              {notice.text}
            </span>
          )}
          {initialQuery && (
            <p>
              预览将筛选「{initialQuery}」。搜索仅影响显示，导入仍按勾选项执行。
            </p>
          )}
          {enabled && (
            <ImportScope
              selected={shelf}
              previous={current?.selection}
              draft={scope?.selection}
              retry={job?.phase === "failed"}
              discard={discard}
              resume={resume}
              libraryUid={libraryUid}
              busy={locked}
              check={check}
            />
          )}
          {enabled && showDictionary && (
            <VocabularyHint open={showDictionary} disabled={locked} />
          )}
          {busy === "预览" && <span role="status">正在恢复预览…</span>}
          {rulesOpen && (
            <ImportRules
              preview={!!current && opened}
              initial={saved}
              locked={locked}
              save={save}
              close={() => setRulesOpen(false)}
              refresh={refreshSuggestions}
            />
          )}
          {current && opened && (
            <SampleResults
              editRules={() => setRulesOpen(true)}
              view={current.view}
              cancellableBatchIds={cancellable}
              result={current.result}
              selection={current.selection}
              description={current.description}
              apply={start}
              busy={locked}
              updating={busy}
              recalculate={recalculate}
              close={(view) => {
                if (!locked) {
                  const paused = { ...current, view };
                  replacePreview(paused);
                  setOpened(false);
                  setNotice(undefined);
                }
              }}
              notice={notice?.area === "preview" ? notice.text : ""}
            />
          )}
        </>
      ) : (
        <>
          <div className="tag-settings-heading">
            <h3>批次记录</h3>
            {notice?.area === "batches" && (
              <span role="status" className="tag-settings-hint">
                {notice.text}
              </span>
            )}
            <button disabled={locked} onClick={() => void run("刷新", refresh)}>
              刷新批次
            </button>
          </div>
          {batches.length ? (
            <>
              <p className="tag-settings-hint">
                已有、屏蔽、待选和新增按作品与 Tag
                计数。冲突、失败和跳过按作品计，跳过含重扫未变化的作品。
              </p>
              <div className="local-import-scroll">
                {batches.map((batch) => (
                  <BatchRow
                    key={batch.id}
                    batch={batch}
                    busy={locked}
                    control={(a) => control(batch.id, a)}
                    undo={() => undo(batch.id)}
                  />
                ))}
              </div>
            </>
          ) : (
            <p className="tag-settings-hint">
              还没有导入批次。抽样预览后确认导入，进度会显示在这里。
            </p>
          )}
        </>
      )}
      {confirm && (
        <div
          style={{ display: "contents" }}
          data-preview-confirm={confirm.importing || rulesOpen || undefined}
        >
          <ConfirmDialog
            {...confirm}
            actionClass={confirm.danger ? "danger" : "primary"}
            onCancel={() => setConfirm(undefined)}
            onConfirm={() => {
              setConfirm(undefined);
              void run(confirm.importing ? "导入" : "确认", confirm.run);
            }}
          />
        </div>
      )}
    </>
  );
}

function VocabularyHint({
  open,
  disabled,
}: {
  open: () => void;
  disabled: boolean;
}) {
  const vocabulary = useResource(commands.ehtagStatus);
  if (!vocabulary.value || vocabulary.value.version) return null;
  return (
    <div className="tag-settings-buttons">
      <span className="tag-settings-hint">
        尚未下载中文词表，部分词会保留原文。
      </span>
      <button disabled={disabled} onClick={open}>
        <Icon name="article" />
        查看中文词表
      </button>
    </div>
  );
}
