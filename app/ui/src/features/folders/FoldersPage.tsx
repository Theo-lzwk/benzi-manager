import { useCallback, useState } from "react";
import {
  ConfirmDialog,
  EmptyState,
  errorMessage,
} from "../../components/Feedback";
import { Rating } from "../../components/Rating";
import {
  commands,
  type FolderMeaning,
  type FolderNodeDto,
  type FolderRuleDto,
  type RootDto,
  type RootId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { splitTagInput, tagNames } from "../detail/tagNames";

const meanings: Record<FolderMeaning, string> = {
  none: "没有含义",
  acquired: "入库时间",
  event: "展会",
  rating: "评分",
  author: "作者",
  circle: "社团",
  type: "出版类型",
  personal_tag: "个人 Tag",
  series: "系列",
  single: "单本",
  author_container: "作者分类",
  topic_container: "主题合集",
  ignore: "忽略",
};

function sameRule(first: FolderRuleDto | null, second: FolderRuleDto) {
  return first?.meaning === second.meaning && first.value === second.value;
}

function describe(rule: FolderRuleDto) {
  if (rule.value === null) return meanings[rule.meaning];
  if (rule.meaning === "rating") return `评分 · ${rule.value} 分`;
  return meanings[rule.meaning] + "：" + rule.value;
}

function describeTag(tag: string) {
  const { namespace, prefix } = splitTagInput(tag);
  return namespace === null ? tag : tagNames[namespace] + "：" + prefix;
}

async function collectSuggestions(rootId: RootId) {
  const suggestions: FolderNodeDto[] = [];
  const pending: (string | null)[] = [null];
  while (pending.length > 0) {
    const nodes = await commands.foldersList({
      rootId,
      parent: pending.pop() ?? null,
    });
    for (const node of nodes) {
      if (node.rule === null && node.suggested !== null) suggestions.push(node);
      if (node.hasChildren) pending.push(node.relPath);
    }
  }
  return suggestions;
}

export function FoldersPage({
  roots,
  revision,
}: {
  roots?: RootDto[];
  revision: number;
}) {
  const [selected, setSelected] = useState<RootId>();
  const root = roots?.find((root) => root.id === selected) ?? roots?.[0];
  return (
    <section className="content-page">
      <div className="page-heading">
        <h2>文件夹含义</h2>
      </div>
      {root ? (
        <>
          <label className="folder-root">
            根目录
            <select
              value={root.id}
              onChange={(event) => setSelected(Number(event.target.value))}
            >
              {roots?.map(({ id, displayName }) => (
                <option key={id} value={id}>
                  {displayName}
                </option>
              ))}
            </select>
          </label>
          <FolderTree key={root.id} rootId={root.id} revision={revision} />
        </>
      ) : roots ? (
        <EmptyState title="暂无根目录" />
      ) : (
        <p role="status">正在读取根目录</p>
      )}
    </section>
  );
}

type SaveRule = (
  node: FolderNodeDto,
  meaning: FolderMeaning,
  value: string | null,
) => Promise<void>;

function FolderTree({
  rootId,
  revision,
}: {
  rootId: RootId;
  revision: number;
}) {
  const { report, notify } = useFeedback();
  const [editRevision, setEditRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [proposal, setProposal] = useState<FolderNodeDto[]>();
  const save: SaveRule = async (node, meaning, value) => {
    setBusy(true);
    try {
      await commands.folderRuleSet({
        rootId,
        relPath: node.relPath,
        meaning,
        value,
      });
      setEditRevision((current) => current + 1);
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  };

  async function prepare() {
    setBusy(true);
    try {
      const proposals = await collectSuggestions(rootId);
      if (proposals.length === 0) notify("没有尚未设置规则的建议");
      else setProposal(proposals);
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  async function adoptAll(nodes: FolderNodeDto[]) {
    setProposal(undefined);
    setBusy(true);
    let saved = 0;
    try {
      const candidates = new Map(
        nodes.map((node) => [node.relPath, node.suggested]),
      );
      const parents = new Set(
        nodes.map((node) => {
          const slash = node.relPath.lastIndexOf("/");
          return slash < 0 ? null : node.relPath.slice(0, slash);
        }),
      );
      for (const parent of parents) {
        for (const node of await commands.foldersList({ rootId, parent })) {
          const suggested = candidates.get(node.relPath);
          if (node.rule !== null || !suggested) continue;
          await commands.folderRuleSet({
            rootId,
            relPath: node.relPath,
            meaning: suggested.meaning,
            value: suggested.value,
          });
          saved++;
        }
      }
    } catch (error) {
      report(error);
    } finally {
      setEditRevision((current) => current + 1);
      setBusy(false);
      if (saved > 0) notify("已采用 " + saved + " 条建议");
    }
  }

  return (
    <>
      <div className="folder-actions">
        <button
          type="button"
          disabled={busy || !!proposal}
          onClick={() => void prepare()}
        >
          全部采用建议
        </button>
      </div>
      <Branch
        rootId={rootId}
        parent={null}
        depth={0}
        revision={revision + editRevision}
        disabled={busy || !!proposal}
        save={save}
      />
      {proposal && (
        <ConfirmDialog
          title="全部采用建议"
          message={
            "将为 " + proposal.length + " 个尚未设置规则的目录采用建议。"
          }
          action="确认采用"
          onCancel={() => setProposal(undefined)}
          onConfirm={() => void adoptAll(proposal)}
        />
      )}
    </>
  );
}

function Branch({
  rootId,
  parent,
  depth,
  revision,
  disabled,
  save,
}: {
  rootId: RootId;
  parent: string | null;
  depth: number;
  revision: number;
  disabled: boolean;
  save: SaveRule;
}) {
  const load = useCallback(
    () => commands.foldersList({ rootId, parent }),
    [rootId, parent],
  );
  const { value, error, reload } = useResource(load, revision);
  if (error)
    return (
      <div role="alert">
        {errorMessage(error)}{" "}
        <button type="button" onClick={reload}>
          重试
        </button>
      </div>
    );
  if (!value) return <p role="status">正在读取文件夹</p>;
  if (!value.length) return <p className="muted">暂无分类或多卷目录</p>;
  return (
    <ul className="folder-branch" aria-label={parent ?? "分类目录"}>
      {value.map((node) => (
        <FolderRow
          key={node.relPath}
          node={node}
          depth={depth}
          revision={revision}
          disabled={disabled}
          save={save}
        />
      ))}
    </ul>
  );
}

function FolderRow({
  node,
  depth,
  revision,
  disabled,
  save,
}: {
  node: FolderNodeDto;
  depth: number;
  revision: number;
  disabled: boolean;
  save: SaveRule;
}) {
  const [expanded, setExpanded] = useState(false);
  const meaning = node.rule?.meaning;
  const suggested =
    node.suggested && !sameRule(node.rule, node.suggested)
      ? node.suggested
      : null;

  return (
    <li>
      <div className="folder-row">
        <div
          className="folder-name"
          style={{ paddingInlineStart: `min(${depth * 1.15}rem, 35%)` }}
        >
          {node.hasChildren && (
            <button
              type="button"
              aria-expanded={expanded}
              aria-label={(expanded ? "收起 " : "展开 ") + node.name}
              onClick={() => setExpanded(!expanded)}
            >
              {expanded ? "▾" : "▸"}
            </button>
          )}
          <span title={node.name}>{node.name}</span>
        </div>
        <small className="folder-count muted">{node.bookCount} 本</small>
        <div className="folder-meaning">
          <select
            aria-label={node.name + "的含义"}
            value={meaning ?? ""}
            disabled={disabled}
            onChange={(event) => {
              const next = event.target.value as FolderMeaning;
              const rating =
                node.suggested?.meaning === "rating"
                  ? node.suggested.value
                  : "6";
              void save(node, next, next === "rating" ? rating : null);
            }}
          >
            <option value="" disabled>
              尚未设置
            </option>
            {Object.entries(meanings).map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
          {meaning === "rating" && (
            <Rating
              value={Number(node.rule?.value)}
              disabled={disabled}
              onChange={(value) =>
                void save(
                  node,
                  value === null ? "none" : meaning,
                  value === null ? null : String(value),
                )
              }
            />
          )}
          {(meaning === "personal_tag" || meaning === "series") && (
            <NameValue
              key={meaning + ":" + (node.rule?.value ?? "")}
              meaning={meaning}
              node={node}
              disabled={disabled}
              save={save}
            />
          )}
        </div>
        {suggested && (
          <>
            <ul className="folder-suggestions" aria-label="建议">
              <li>建议：{describe(suggested)}</li>
              {node.suggestedTags?.map((tag) => (
                <li key={tag}>{describeTag(tag)}</li>
              ))}
            </ul>
            <button
              type="button"
              disabled={disabled}
              onClick={() =>
                void save(node, suggested.meaning, suggested.value)
              }
            >
              采用
            </button>
          </>
        )}
      </div>
      {expanded && node.hasChildren && (
        <Branch
          rootId={node.rootId}
          parent={node.relPath}
          depth={depth + 1}
          revision={revision}
          disabled={disabled}
          save={save}
        />
      )}
    </li>
  );
}

function NameValue({
  meaning,
  node,
  disabled,
  save,
}: {
  meaning: "personal_tag" | "series";
  node: FolderNodeDto;
  disabled: boolean;
  save: SaveRule;
}) {
  const [value, setValue] = useState(node.rule?.value ?? "");
  return (
    <form
      className="folder-value-form"
      onSubmit={(event) => {
        event.preventDefault();
        void save(node, meaning, value.trim() || null);
      }}
    >
      <input
        aria-label={node.name + "的" + meanings[meaning] + "名称"}
        placeholder={node.name}
        value={value}
        disabled={disabled}
        onChange={(event) => setValue(event.target.value)}
      />
      <button
        type="submit"
        disabled={disabled || value.trim() === (node.rule?.value ?? "")}
      >
        保存
      </button>
    </form>
  );
}
