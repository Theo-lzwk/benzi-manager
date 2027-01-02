import type {
  LocalImportBatch,
  LocalImportCounts,
  LocalImportWork,
  LocalImportCommand,
} from "../../ipc";
import { displayTagName, tagNames } from "../detail/tagNames";

export const actionNames: Record<string, string> = {
  existing: "已有",
  blocked: "已屏蔽",
  alias_ignored: "模糊关键词忽略",
  rejected: "单部否决",
  pending: "加入待选",
  auto: "自动采纳",
  conflict: "冲突",
  skipped: "跳过",
  suggested: "已在待选",
  failed: "失败",
  ok: "有效",
  excluded: "本次排除",
};
const sources: Record<string, string> = {
  ehdl: "EH 下载器 info.txt",
  eze: "EZE info.json",
  comic_info: "ComicInfo.xml",
  hath: "H@H",
  eh_json: "E-Hentai JSON",
};
export const reasons: Record<string, string> = {
  work_limit: "作品包含的版本或 Tag 超限",
  previous_mapping: "沿用之前的次级 Tag 规则",
  mapping_changed: "次级 Tag 规则发生变化，请核对",
  invalid_metadata: "格式或字段错误",
  field_limit: "字段或 Tag 过多",
  encoding: "不支持的编码",
  no_tags: "没有可读 Tag",
  size_limit: "文件或压缩比超限",
  unsafe_path: "路径或链接不安全",
  read_error: "读取失败",
  invalid_archive: "压缩包异常",
  ambiguous_root: "无法确认作品根目录",
  no_metadata: "没有附带文件",
  nested_archive: "不支持嵌套压缩包",
  offline: "目录离线",
  inactive: "版本不可用",
  archives_disabled: "未开启压缩包检查",
  outside_scope: "有版本位于所选范围外",
  edition_conflict: "多个版本的证据不一致",
  gallery_conflict: "画廊编号不一致",
  page_count: "页数不一致",
  source_conflict: "不同文件中的 Tag 不一致",
  synonym: "同义合并",
  needs_mapping: "请手动确认次级 Tag",
  unknown_namespace: "待指定分类",
  ambiguous: "存在多个匹配，请指定",
  excluded: "本次不导入",
  already_present: "已确认",
  rejected: "曾被拒绝或手动移除",
  blocked: "已设置屏蔽",
  alias_ignored:
    "请到「词库与规则 → Tag管理 → 更多规则 → 模糊关键词」处理，或修改这个次级 Tag",
  already_pending: "已在待确认列表",
  check_evidence: "请核对来源",
  tag_limit: "超过分类上限",
  category_disabled: "此分类已跳过",
};
const stateNames: Record<string, string> = {
  queued: "排队中",
  running: "执行中",
  paused: "已暂停",
  completed: "已完成",
  partial: "部分失败",
  cancelled: "已取消",
  undone: "已撤销",
  partial_undo: "部分撤销",
};
const scopeNames: Record<string, string> = {
  sample: "抽样",
  full: "所选范围",
  scan: "扫描补标",
};
const controls: Record<LocalImportCommand, string> = {
  pause: "暂停",
  resume: "继续",
  cancel: "取消批次",
  retry: "重试失败项",
};

export function Counts({
  counts,
  preview = false,
}: {
  counts: LocalImportCounts;
  preview?: boolean;
}) {
  const values = [
    ["检查作品", counts.checked],
    ["有效版本", counts.valid],
    ["已有", counts.existing],
    ["屏蔽", counts.blocked],
    ["待选", counts.pending],
    [preview ? "拟采纳" : "新增", counts.added],
    ["冲突", counts.conflicts],
    ["失败", counts.failed],
    ["跳过", counts.skipped],
  ];
  return (
    <dl className="local-import-counts">
      {values.map(([name, count]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{count}</dd>
        </div>
      ))}
    </dl>
  );
}

export function WorkDetails({ works }: { works: LocalImportWork[] }) {
  return (
    <div className="local-import-scroll">
      {works.map((work) => (
        <article key={work.workId}>
          <strong>{work.title}</strong>
          {work.editions.map((edition) => (
            <p key={edition.editionId} className="tag-settings-hint">
              {[
                edition.source
                  .split("+")
                  .map((source) => sources[source] ?? source)
                  .join(" + "),
                actionNames[edition.status] ?? edition.status,
                reasons[edition.reason] ?? edition.reason,
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          ))}
          {work.tags.map((tag, i) => (
            <div className="local-import-diff" key={i}>
              <b>{actionNames[tag.action] ?? tag.action}</b>
              <span>
                {tag.rawTag}
                {tag.namespace && (
                  <>
                    {" "}
                    →{" "}
                    {Object.hasOwn(tagNames, tag.namespace)
                      ? tagNames[tag.namespace as keyof typeof tagNames]
                      : tag.namespace}{" "}
                    · {displayTagName(tag.namespace, tag.name)}
                  </>
                )}
                {tag.reason &&
                  "（" + (reasons[tag.reason] ?? tag.reason) + "）"}
              </span>
            </div>
          ))}
        </article>
      ))}
    </div>
  );
}

export function BatchRow({
  batch,
  busy,
  control,
  undo,
}: {
  batch: LocalImportBatch;
  busy: boolean;
  control: (action: LocalImportCommand) => void;
  undo: () => void;
}) {
  const { state, counts, id } = batch;
  const running = ["queued", "running"].includes(state);
  const actions: LocalImportCommand[] = running
    ? ["pause", "cancel"]
    : state === "paused"
      ? ["resume", "cancel"]
      : state === "partial"
        ? ["retry"]
        : [];
  return (
    <article>
      <div className="tag-settings-heading">
        <strong>
          #{id} · {scopeNames[batch.scope] ?? batch.scope} ·{" "}
          {stateNames[state] ?? state}
        </strong>
        <span className="tag-settings-hint">
          {new Date(batch.createdAt).toLocaleString()} · {counts.checked} /{" "}
          {batch.total} 部
        </span>
      </div>
      {running && batch.total > 0 && (
        <progress
          max={batch.total}
          value={counts.checked}
          aria-label={"批次 " + id + " 进度"}
        />
      )}
      <Counts counts={counts} />
      <div className="tag-settings-buttons">
        {actions.map((a) => (
          <button
            key={a}
            type="button"
            disabled={busy}
            onClick={() => control(a)}
          >
            {controls[a]}
          </button>
        ))}
        {["completed", "partial", "cancelled"].includes(state) && (
          <button type="button" disabled={busy} onClick={undo}>
            预览撤销
          </button>
        )}
      </div>
    </article>
  );
}
