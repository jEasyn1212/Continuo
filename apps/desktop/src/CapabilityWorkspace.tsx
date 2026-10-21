import { remoteExecution, executionLabel } from "./api";
import { useCallback, useEffect, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Adapter, call, Entity } from "./api";
import { Icon, ModulePage, PageActions, HelpTip } from "./ui";
import { SkillScopes } from "./SkillScopes";
import { useUnsavedChanges } from "./useUnsavedChanges";
import { useDiscardConfirmation } from "./useDiscardConfirmation";
type PackageFile = {
  relative: string;
  hash: string;
  size: number;
  executable_bit: boolean;
};
type Package = {
  name: string;
  description: string;
  digest: string;
  files: PackageFile[];
};
type Source = {
  type: "local" | "github";
  owner?: string;
  repo?: string;
  reference?: string;
  directory?: string;
  commit?: string;
};
type Preview = {
  ticket: string;
  candidates: { package: Package; source: Source }[];
  expected_revision?: string;
  update_id?: string;
  changes?: { relative: string; status: string }[];
};
type Inspection = {
  record: Entity;
  package: Package;
  source: Source;
  directory: string;
};
type Version = {
  revision: string;
  deleted: boolean;
  package?: Package;
  source?: Source;
};
type Props = {
  initialSelected?: string | null;
  onConfigureAgents?: () => void;
  onOpenWorkspaces?: () => void;
  writable: boolean;
  adapters: Adapter[];
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onDirtyChange?: (dirty: boolean) => void;
  admin?: boolean;
  networkAllowed?: boolean;
  onBusyChange?: (busy: boolean) => void;
};
function bytes(n: number) {
  return n < 1024
    ? `${n} B`
    : n < 1048576
      ? `${(n / 1024).toFixed(1)} KB`
      : `${(n / 1048576).toFixed(1)} MB`;
}
function sourceLabel(s?: Source) {
  return s?.type === "github" ? `${s.owner}/${s.repo}` : "本地导入";
}
function MarkdownPreview({ text }: { text: string }) {
  const content = text.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n/, "");
  return (
    <article className="skill-markdown">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        components={{
          img: ({ alt }) => (
            <span className="help">[图片：{alt || "包内资源"}]</span>
          ),
          a: ({ children, href }) =>
            href?.startsWith("https://") || href?.startsWith("http://") ? (
              <a href={href} target="_blank" rel="noopener noreferrer">
                {children}
              </a>
            ) : (
              <span>{children}</span>
            ),
        }}
      >
        {content}
      </ReactMarkdown>
    </article>
  );
}
export function CapabilityWorkspace(props: Props) {
  const [tab, setTab] = useState("scopes"),
    [librarySelection, setLibrarySelection] = useState<string | null>(null),
    [dirty, setDirty] = useState(false),
    [busy, setBusy] = useState(false);
  const { confirm, confirmation } = useDiscardConfirmation();
  const reportBusy = useCallback(
    (b: boolean) => {
      setBusy(b);
      props.onBusyChange?.(b);
    },
    [props.onBusyChange],
  );
  const reportDirty = useCallback(
    (d: boolean) => {
      setDirty(d);
      props.onDirtyChange?.(d);
    },
    [props.onDirtyChange],
  );
  const navigation = (
    <div
      className="ui-tabs capability-tabs"
      role="tablist"
      aria-label="Skills 页面"
    >
      {[
        ["scopes", "安装"],
        ["skills", "仓库"],
      ].map(([id, label]) => (
        <button
          key={id}
          role="tab"
          aria-selected={tab === id}
          aria-controls={`skill-panel-${id}`}
          disabled={busy}
          onClick={() =>
            void (async () => {
              if (dirty && !(await confirm("切换将放弃未完成的内容。"))) return;
              setDirty(false);
              props.onDirtyChange?.(false);
              setTab(id);
            })()
          }
        >
          {label}
        </button>
      ))}
    </div>
  );
  return (
    <ModulePage
      className="capability-center"
      title="Skills"
      help="管理完整 Skill 文件包。安装页查看各个 agent 和工作区的安装情况，仓库页管理来源、版本和标签。"
      tabs={navigation}
    >
      <div role="tabpanel" id={`skill-panel-${tab}`}>
        {tab === "skills" ? (
          <SkillLibrary
            {...props}
            initialSelected={librarySelection}
            onDirtyChange={reportDirty}
            onBusyChange={reportBusy}
          />
        ) : (
          <SkillScopes
            {...props}
            onBusyChange={reportBusy}
            onManageSkill={(id) => {
              setLibrarySelection(id);
              setTab("skills");
            }}
          />
        )}
      </div>
      {confirmation}
    </ModulePage>
  );
}

export function SkillLibrary({
  initialSelected,
  writable,
  admin = false,
  networkAllowed = false,
  refreshSignal,
  onChange,
  onDirtyChange,
  onBusyChange,
}: Props) {
  const [records, setRecords] = useState<Entity[]>([]),
    [selected, setSelected] = useState<string | null>(initialSelected ?? null),
    [inspection, setInspection] = useState<Inspection | null>(null);
  const [query, setQuery] = useState(""),
    [tagFilter, setTagFilter] = useState(""),
    [tagDraft, setTagDraft] = useState(""),
    [busy, setBusy] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState("");
  const [adding, setAdding] = useState(false),
    [source, setSource] = useState("github"),
    [url, setUrl] = useState(""),
    [reference, setReference] = useState(""),
    [directory, setDirectory] = useState(""),
    [local, setLocal] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null),
    [candidate, setCandidate] = useState(""),
    [update, setUpdate] = useState<{ id: string; revision: string } | null>(
      null,
    );
  const [file, setFile] = useState("SKILL.md"),
    [content, setContent] = useState<{
      content: string | null;
      size: number;
      binary_or_large: boolean;
    } | null>(null),
    [fileError, setFileError] = useState(""),
    [raw, setRaw] = useState(false);
  const [conflictRevision, setConflictRevision] = useState("");
  const [history, setHistory] = useState<Version[] | null>(null),
    [remove, setRemove] = useState(false);
  const { confirm, confirmation } = useDiscardConfirmation();
  useUnsavedChanges(
    (adding && (!!url || !!local || !!preview)) || !!tagDraft.trim(),
    onDirtyChange,
  );
  useEffect(() => {
    onBusyChange?.(busy);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);
  const canWrite = writable && admin;
  const selectedRecord = records.find((r) => r.id === selected);
  const selectedRevision = selectedRecord?.heads
    .map((h) => h.revision)
    .join(",");
  async function load() {
    const result = await call<{ entities: Entity[] }>("entity.list", {
      kind: "capability",
    });
    setRecords(result.entities.filter((r) => !!r.heads[0].data.package));
  }
  useEffect(() => {
    let stopped = false;
    void call<{ entities: Entity[] }>("entity.list", { kind: "capability" })
      .then((r) => {
        if (!stopped)
          setRecords(r.entities.filter((e) => !!e.heads[0].data.package));
      })
      .catch((e) => {
        if (!stopped) setError(String(e));
      });
    return () => {
      stopped = true;
    };
  }, [refreshSignal]);
  useEffect(() => {
    let stopped = false;
    setInspection(null);
    setHistory(null);
    setRemove(false);
    setConflictRevision("");
    if (!selected || selectedRecord?.conflicted) return;
    void call<Inspection>("skill.inspect", { id: selected })
      .then((r) => {
        if (!stopped) setInspection(r);
      })
      .catch((e) => {
        if (!stopped) setError(String(e));
      });
    return () => {
      stopped = true;
    };
  }, [selected, selectedRevision, refreshSignal]);
  const conflictHead = selectedRecord?.conflicted
    ? selectedRecord.heads.find((h) => h.revision === conflictRevision)
    : undefined;
  const pkg = adding
    ? preview?.candidates.find((c) => c.package.digest === candidate)?.package
    : ((conflictHead?.data.package as Package | undefined) ??
      inspection?.package);
  useEffect(() => {
    let stopped = false;
    setContent(null);
    setFileError("");
    if (!pkg) return;
    const relative = pkg.files.some((f) => f.relative === file)
      ? file
      : "SKILL.md";
    if (relative !== file) {
      setFile(relative);
      return;
    }
    const params =
      preview && adding
        ? { ticket: preview.ticket, package_digest: pkg.digest, relative }
        : {
            id: selected,
            ...(conflictHead ? { revision: conflictHead.revision } : {}),
            relative,
          };
    void call<typeof content & {}>("skill.read_file", params)
      .then((r) => {
        if (!stopped) setContent(r);
      })
      .catch((e) => {
        if (!stopped) setFileError(String(e));
      });
    return () => {
      stopped = true;
    };
  }, [pkg?.digest, preview?.ticket, adding, selected, file, conflictRevision]);
  async function action(fn: () => Promise<void>, mutates = false) {
    setBusy(true);
    setError("");
    try {
      await fn();
      if (mutates) {
        await load();
        await onChange();
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  async function closeAdd() {
    if (
      (url || local || preview) &&
      !(await confirm("关闭将放弃本次添加或更新预览，已安装的 Skill 保留。"))
    )
      return;
    reset();
  }
  function reset() {
    setAdding(false);
    setPreview(null);
    setCandidate("");
    setUpdate(null);
    setUrl("");
    setLocal("");
    setDirectory("");
    setReference("");
    setFile("SKILL.md");
  }
  function beginLocalUpdate() {
    reset();
    setUpdate({
      id: selected!,
      revision: inspection!.record.heads[0].revision,
    });
    setSource("local");
    setAdding(true);
  }
  function acceptPreview(p: Preview) {
    setPreview(p);
    setCandidate(p.candidates[0]?.package.digest ?? "");
    setFile("SKILL.md");
  }
  const tagsOf = (r: Entity) => (r.heads[0].data.tags ?? []) as string[];
  const allTags = [
    ...new Map(
      records.flatMap(tagsOf).map((t) => [t.toLocaleLowerCase(), t]),
    ).values(),
  ].sort((a, b) => a.localeCompare(b));
  useEffect(() => {
    if (
      tagFilter.startsWith("tag:") &&
      !records.some((r) =>
        ((r.heads[0].data.tags ?? []) as string[]).some(
          (t) => `tag:${t.toLocaleLowerCase()}` === tagFilter,
        ),
      )
    )
      setTagFilter("");
  }, [records, tagFilter]);
  const currentTags = inspection
    ? ((inspection.record.heads[0].data.tags ?? []) as string[])
    : [];
  const visible = records.filter(
    (r) =>
      `${r.heads[0].name} ${r.heads[0].data.description ?? ""} ${tagsOf(r).join(" ")}`
        .toLocaleLowerCase()
        .includes(query.toLocaleLowerCase()) &&
      (!tagFilter ||
        (tagFilter === "untagged"
          ? !tagsOf(r).length
          : tagsOf(r).some(
              (t) => `tag:${t.toLocaleLowerCase()}` === tagFilter,
            ))),
  );
  async function saveTags(tags: string[]) {
    if (!inspection) return;
    await action(async () => {
      await call("skill.set_tags", {
        id: inspection.record.id,
        expected_revision: inspection.record.heads[0].revision,
        tags,
      });
      setTagDraft("");
    }, true);
  }
  return (
    <>
      <PageActions>
        <HelpTip label="Skill 仓库">
          保存完整文件，管理来源、版本和标签。
        </HelpTip>
        {!adding && (
          <button
            className="primary"
            disabled={!canWrite || busy}
            onClick={() =>
              void (async () => {
                if (
                  tagDraft.trim() &&
                  !(await confirm("添加 Skill 将放弃未保存的标签。"))
                )
                  return;
                setTagDraft("");
                reset();
                setAdding(true);
                setNotice("");
              })()
            }
          >
            ＋ 添加 Skill
          </button>
        )}
      </PageActions>
      {error && (
        <div className="error" role="alert">
          {error}
        </div>
      )}
      {notice && (
        <div className="notice" role="status">
          {notice}
        </div>
      )}
      {!canWrite && (
        <div className="notice">
          当前入口可预览 Skill；添加和安装管理需要本机写入及管理权限。
        </div>
      )}
      <div className="entity-workspace skill-library">
        <section className="entity-list">
          <h2>
            仓库 <span>{records.length}</span>
          </h2>
          <input
            aria-label="搜索已添加的 Skill"
            placeholder="搜索已添加的 Skill"
            value={query}
            disabled={busy}
            onChange={(e) => setQuery(e.target.value)}
          />
          <select
            aria-label="标签筛选"
            value={tagFilter}
            disabled={busy}
            onChange={(e) => setTagFilter(e.target.value)}
          >
            <option value="">全部标签</option>
            <option value="untagged">未添加标签</option>
            {allTags.map((tag) => (
              <option
                key={tag.toLocaleLowerCase()}
                value={`tag:${tag.toLocaleLowerCase()}`}
              >
                {tag}
              </option>
            ))}
          </select>
          {!records.length && (
            <div className="empty">
              <Icon name="file" size={24} />
              <h3>带入你的第一个 Skill</h3>
              <p>
                添加 GitHub
                来源，或导入本机目录、ZIP。完整文件保存在本机，并可跨设备同步。
              </p>
            </div>
          )}
          {visible.map((r) => (
            <button
              key={r.id}
              className={`entity ${selected === r.id && !adding ? "selected" : ""}`}
              disabled={busy || adding}
              onClick={() =>
                void (async () => {
                  if (
                    selected !== r.id &&
                    tagDraft.trim() &&
                    !(await confirm("切换 Skill 将放弃未保存的标签。"))
                  )
                    return;
                  setTagDraft("");
                  setSelected(r.id);
                  setFile("SKILL.md");
                  setError("");
                })()
              }
            >
              <strong>{r.heads[0].name}</strong>
              <small>
                {r.conflicted
                  ? "存在并发版本"
                  : sourceLabel(r.heads[0].data.skill_source as Source)}{" "}
                · {String((r.heads[0].data.package as Package).files.length)}{" "}
                个文件
              </small>
              {!!tagsOf(r).length && (
                <span className="skill-tags">
                  {tagsOf(r).map((tag) => (
                    <span className="skill-tag" key={tag}>
                      {tag}
                    </span>
                  ))}
                </span>
              )}
            </button>
          ))}
          {!!records.length && !visible.length && (
            <p className="skill-list-empty">没有匹配的 Skill。</p>
          )}
        </section>
        <section className="detail skill-detail">
          {adding ? (
            <>
              <div className="skill-detail-heading">
                <div>
                  <h2>
                    {update ? "更新 Skill" : "添加 Skill"}{" "}
                    <HelpTip label="Skill 来源">
                      选择 GitHub、本机目录或 ZIP，预览完整文件包后确认保存。
                    </HelpTip>
                  </h2>
                </div>
                <button disabled={busy} onClick={() => void closeAdd()}>
                  取消
                </button>
              </div>
              {!preview && (
                <form
                  className="skill-source-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void action(async () => {
                      let p = await call<Preview>(
                        source === "github"
                          ? "skill.preview_github"
                          : "skill.preview_local",
                        source === "github"
                          ? {
                              url,
                              ...(reference ? { reference } : {}),
                              ...(directory ? { directory } : {}),
                            }
                          : { path: local },
                      );
                      if (update)
                        p = await call<Preview>("skill.compare_preview", {
                          id: update.id,
                          expected_revision: update.revision,
                          ticket: p.ticket,
                        });
                      acceptPreview(p);
                    });
                  }}
                >
                  <fieldset
                    className="skill-source-fields"
                    disabled={busy || !canWrite}
                  >
                    <div
                      className="ui-tabs skill-source-tabs"
                      role="tablist"
                      aria-label="Skill 来源"
                    >
                      {[
                        ["github", "GitHub"],
                        ["local", "本地目录 / ZIP"],
                      ].map(([id, label]) => (
                        <button
                          type="button"
                          role="tab"
                          aria-selected={source === id}
                          key={id}
                          onClick={() => setSource(id)}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                    {source === "github" ? (
                      <>
                        <label>
                          GitHub 仓库
                          <input
                            required
                            placeholder="https://github.com/owner/repo"
                            value={url}
                            onChange={(e) => setUrl(e.target.value)}
                          />
                        </label>
                        <div className="capability-pair">
                          <label>
                            分支、标签或 commit
                            <input
                              placeholder="留空使用仓库默认分支"
                              value={reference}
                              onChange={(e) => setReference(e.target.value)}
                            />
                          </label>
                          <label>
                            仓库内目录
                            <input
                              placeholder="可选，例如 skills/my-skill"
                              value={directory}
                              onChange={(e) => setDirectory(e.target.value)}
                            />
                          </label>
                        </div>
                        {!networkAllowed && (
                          <p className="help">
                            当前连接未开启网络权限，可使用本地导入。
                          </p>
                        )}
                      </>
                    ) : (
                      <>
                        <label>
                          {remoteExecution()
                            ? `${executionLabel()} 上的目录或 ZIP 路径`
                            : "本机目录或 ZIP 路径"}
                          <input
                            required
                            placeholder="运行 Continuo 的设备上的绝对路径"
                            value={local}
                            onChange={(e) => setLocal(e.target.value)}
                          />
                        </label>
                        {remoteExecution() && (
                          <p className="help">
                            请填写远程主机上的路径；此版本不从客户端自动上传文件。
                          </p>
                        )}
                        <div className="actions">
                          {[
                            ["directory", "选择目录…"],
                            ["zip", "选择 ZIP…"],
                          ].map(([kind, label]) => (
                            <button
                              type="button"
                              key={kind}
                              disabled={remoteExecution()}
                              onClick={() =>
                                void action(async () => {
                                  const r = await call<{
                                    path: string;
                                    cancelled: boolean;
                                  }>("skill.choose_source", { kind });
                                  if (!r.cancelled) setLocal(r.path);
                                })
                              }
                            >
                              {label}
                            </button>
                          ))}
                        </div>
                      </>
                    )}
                    <div className="actions">
                      <button
                        className="primary"
                        disabled={source === "github" && !networkAllowed}
                      >
                        预览来源
                      </button>
                    </div>
                    <p className="help">
                      导入完整 Skill
                      文件，原目录保持不变。确认前可预览内容；不会执行脚本或安装依赖。
                    </p>
                  </fieldset>
                </form>
              )}
              {preview && (
                <>
                  <label>
                    选择本次来源中的 Skill
                    <select
                      disabled={busy}
                      value={candidate}
                      onChange={(e) => {
                        const digest = e.target.value;
                        if (update)
                          void action(async () => {
                            setPreview(
                              await call<Preview>("skill.compare_preview", {
                                id: update.id,
                                expected_revision: update.revision,
                                ticket: preview.ticket,
                                package_digest: digest,
                              }),
                            );
                            setCandidate(digest);
                            setFile("SKILL.md");
                          });
                        else {
                          setCandidate(digest);
                          setFile("SKILL.md");
                        }
                      }}
                    >
                      {preview.candidates.map((c) => (
                        <option key={c.package.digest} value={c.package.digest}>
                          {c.package.name} · {c.source.directory || "根目录"}
                        </option>
                      ))}
                    </select>
                  </label>
                  <p className="help">
                    {sourceLabel(
                      preview.candidates.find(
                        (c) => c.package.digest === candidate,
                      )?.source,
                    )}{" "}
                    · {pkg?.files.length} 个文件 ·{" "}
                    {bytes(pkg?.files.reduce((n, f) => n + f.size, 0) ?? 0)}
                  </p>
                  {preview.changes && (
                    <details open>
                      <summary>文件变化 · {preview.changes.length}</summary>
                      {preview.changes.length ? (
                        preview.changes.map((c) => (
                          <p className="help" key={c.relative}>
                            {
                              (
                                {
                                  added: "新增",
                                  modified: "修改",
                                  removed: "删除",
                                } as Record<string, string>
                              )[c.status]
                            }{" "}
                            · <code>{c.relative}</code>
                          </p>
                        ))
                      ) : (
                        <p className="help">Skill 内容未变化。</p>
                      )}
                    </details>
                  )}
                  <div className="actions">
                    <button
                      className="primary"
                      disabled={
                        busy ||
                        !canWrite ||
                        !candidate ||
                        preview.changes?.length === 0
                      }
                      onClick={() =>
                        void action(async () => {
                          const r = await call<Entity>("skill.import", {
                            ticket: preview.ticket,
                            package_digest: candidate,
                            confirm_import: true,
                            ...(update
                              ? {
                                  id: update.id,
                                  expected_revision: update.revision,
                                }
                              : {}),
                          });
                          reset();
                          setSelected(r.id);
                          setNotice(
                            update
                              ? "新版本已保存。已应用目标请重新应用配置；工作区请重新生成。"
                              : "完整 Skill 已保存，可在身份、预设或工作区中关联使用。",
                          );
                        }, true)
                      }
                    >
                      {update ? "确认更新" : "确认添加"}
                    </button>
                    <button
                      disabled={busy}
                      onClick={() => {
                        setPreview(null);
                        setCandidate("");
                      }}
                    >
                      重新选择来源
                    </button>
                  </div>
                </>
              )}
            </>
          ) : selectedRecord?.conflicted ? (
            <>
              <h2>需要整理并发版本</h2>
              <p className="help">
                各版本的完整包均保留。选择并预览要使用的版本；确认后创建一个合并版本，引用全部当前版本。
              </p>
              <label>
                选择冲突版本
                <select
                  disabled={busy}
                  value={conflictRevision}
                  onChange={(e) => {
                    setConflictRevision(e.target.value);
                    setFile("SKILL.md");
                  }}
                >
                  <option value="">请选择…</option>
                  {selectedRecord.heads.map((h) => (
                    <option key={h.revision} value={h.revision}>
                      {(h.data.package as Package)?.digest.slice(0, 12)} ·{" "}
                      {sourceLabel(h.data.skill_source as Source)}
                      {h.deleted ? " · 已删除" : ""}
                    </option>
                  ))}
                </select>
              </label>
              <button
                className="primary"
                disabled={busy || !canWrite || !conflictHead}
                onClick={() =>
                  void action(async () => {
                    await call("entity.resolve", {
                      id: selected,
                      expected_heads: selectedRecord.heads.map(
                        (h) => h.revision,
                      ),
                      name: conflictHead!.name,
                      data: conflictHead!.data,
                      deleted: conflictHead!.deleted,
                    });
                    setConflictRevision("");
                    setNotice("并发版本已明确整理，完整历史仍保留。");
                  }, true)
                }
              >
                确认使用所选版本
              </button>
            </>
          ) : inspection ? (
            <>
              <div className="skill-detail-heading">
                <div>
                  <h2>{inspection.package.name}</h2>
                  <p className="help">{inspection.package.description}</p>
                </div>
                <span className="status">只读预览</span>
              </div>
              <div className="skill-provenance">
                <span>{sourceLabel(inspection.source)}</span>
                <code>
                  {inspection.source?.commit?.slice(0, 12) ||
                    inspection.package.digest.slice(0, 12)}
                </code>
                <span>{inspection.package.files.length} 个文件</span>
                <span>
                  {bytes(
                    inspection.package.files.reduce((n, f) => n + f.size, 0),
                  )}
                </span>
              </div>
              <section className="skill-tag-editor" aria-label="Skill 标签">
                <div className="skill-tag-heading">
                  <h3>标签</h3>
                  <span>仅用于分类，不改变原文件</span>
                </div>
                <div className="skill-tags">
                  {currentTags.map((tag) => (
                    <span className="skill-tag" key={tag}>
                      {tag}
                      <button
                        type="button"
                        aria-label={`移除标签 ${tag}`}
                        disabled={busy || !writable}
                        onClick={() =>
                          void saveTags(currentTags.filter((t) => t !== tag))
                        }
                      >
                        ×
                      </button>
                    </span>
                  ))}
                  {!currentTags.length && (
                    <span className="help">还没有标签</span>
                  )}
                </div>
                {writable && (
                  <form
                    className="skill-tag-form"
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (tagDraft.trim())
                        void saveTags([...currentTags, tagDraft.trim()]);
                    }}
                  >
                    <input
                      aria-label="添加标签"
                      placeholder="输入标签，按 Enter 添加"
                      value={tagDraft}
                      maxLength={32}
                      list="skill-existing-tags"
                      disabled={busy || currentTags.length >= 32}
                      onChange={(e) => setTagDraft(e.target.value)}
                    />
                    <datalist id="skill-existing-tags">
                      {allTags.map((tag) => (
                        <option key={tag} value={tag} />
                      ))}
                    </datalist>
                    <button
                      type="submit"
                      className="secondary"
                      disabled={
                        busy || !tagDraft.trim() || currentTags.length >= 32
                      }
                    >
                      添加标签
                    </button>
                  </form>
                )}
              </section>
              <div className="actions">
                <button
                  disabled={
                    busy ||
                    !canWrite ||
                    (inspection.source?.type === "github" && !networkAllowed)
                  }
                  onClick={() =>
                    inspection.source?.type === "github"
                      ? void action(async () => {
                          const p = await call<Preview>(
                            "skill.update_preview",
                            { id: selected },
                          );
                          if (
                            p.expected_revision !==
                            inspection.record.heads[0].revision
                          )
                            throw new Error(
                              "Skill 已变化，请刷新后再检查更新。",
                            );
                          setUpdate({
                            id: selected!,
                            revision: p.expected_revision,
                          });
                          setAdding(true);
                          acceptPreview(p);
                        })
                      : beginLocalUpdate()
                  }
                >
                  {inspection.source?.type === "github"
                    ? "检查更新"
                    : "导入新版本"}
                </button>
                <button
                  disabled={busy}
                  onClick={() =>
                    void action(async () =>
                      setHistory(
                        (
                          await call<{ versions: Version[] }>(
                            "skill.versions",
                            { id: selected },
                          )
                        ).versions,
                      ),
                    )
                  }
                >
                  版本记录
                </button>
                <button
                  disabled={busy || !canWrite}
                  onClick={() => setRemove(true)}
                >
                  移除
                </button>
              </div>
              {remove && (
                <div className="notice">
                  <p>
                    从仓库移除这个
                    Skill？历史保留。身份和预设的关联需要调整，现有投递请重新应用配置。
                  </p>
                  <div className="actions">
                    <button
                      className="danger"
                      disabled={busy}
                      onClick={() =>
                        void action(async () => {
                          await call("entity.delete", {
                            id: selected,
                            expected_revision:
                              inspection.record.heads[0].revision,
                          });
                          setSelected(null);
                          setTagDraft("");
                          setRemove(false);
                        }, true)
                      }
                    >
                      确认移除
                    </button>
                    <button disabled={busy} onClick={() => setRemove(false)}>
                      保留
                    </button>
                  </div>
                </div>
              )}
              {history && (
                <details open>
                  <summary>已保存版本</summary>
                  {history
                    .filter((v) => v.package && !v.deleted)
                    .map((v) => (
                      <div className="skill-version" key={v.revision}>
                        <code>{v.package!.digest.slice(0, 12)}</code>
                        <small>{sourceLabel(v.source)}</small>
                        <button
                          disabled={
                            busy ||
                            !canWrite ||
                            v.package!.digest === inspection.package.digest
                          }
                          onClick={() =>
                            void action(async () => {
                              await call("skill.restore_version", {
                                id: selected,
                                expected_revision:
                                  inspection.record.heads[0].revision,
                                revision: v.revision,
                              });
                              setNotice(
                                "所选历史包已成为一个新版本。原历史保留，请重新应用目标配置。",
                              );
                            }, true)
                          }
                        >
                          使用此版本
                        </button>
                      </div>
                    ))}
                </details>
              )}
              <p className="help">
                在身份、预设或工作区中选择此 Skill，然后应用到对应
                agent/profile。原生目录连接到完整包；是否在当前会话重新加载由
                agent 决定。
              </p>
              <details>
                <summary>本机文件位置</summary>
                <code className="skill-path">{inspection.directory}</code>
                <p className="help">
                  这是校验后的版本副本。请在原项目中维护 Skill，再导入新版本。
                </p>
              </details>
            </>
          ) : (
            !adding && (
              <div className="empty">
                <Icon name="file" size={26} />
                <h3>{selected ? "正在读取完整包…" : "选择一个 Skill"}</h3>
                <p>预览原文件、查看来源和版本，再组合到你的工作方式中。</p>
              </div>
            )
          )}
          {pkg && (
            <div className="skill-files">
              <aside aria-label="Skill 文件树">
                {pkg.files.map((f) => (
                  <button
                    disabled={busy}
                    key={f.relative}
                    className={file === f.relative ? "selected" : ""}
                    onClick={() => {
                      setFile(f.relative);
                      setRaw(false);
                    }}
                  >
                    <Icon name="file" size={13} />
                    <span>{f.relative}</span>
                    <small>{bytes(f.size)}</small>
                  </button>
                ))}
              </aside>
              <section aria-label="Skill 文件预览">
                <div className="skill-preview-heading">
                  <code>{file}</code>
                  {file.endsWith(".md") && (
                    <button disabled={!content} onClick={() => setRaw(!raw)}>
                      {raw ? "预览 Markdown" : "查看原文"}
                    </button>
                  )}
                </div>
                {fileError ? (
                  <p role="alert">{fileError}</p>
                ) : !content ? (
                  <p className="help">正在读取…</p>
                ) : content.content === null ? (
                  <p className="help">
                    此文件为二进制或超过预览大小限制；原文件已完整保存。
                  </p>
                ) : file.endsWith(".md") && !raw ? (
                  <MarkdownPreview text={content.content} />
                ) : (
                  <pre className="skill-source">{content.content}</pre>
                )}
              </section>
            </div>
          )}
        </section>
      </div>
      {confirmation}
    </>
  );
}
