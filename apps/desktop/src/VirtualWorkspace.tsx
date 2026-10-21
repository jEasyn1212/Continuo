import { remoteExecution, executionLabel } from "./api";
import { useEffect, useRef, useState } from "react";
import { Adapter, call, Entity, Event } from "./api";
import { Icon, Tabs, PageTitle, HelpTip } from "./ui";
import { useDiscardConfirmation } from "./useDiscardConfirmation";
import { ProjectSetup } from "./ProjectSetup";
import { SourceFile } from "./SourceFile";
import { useUnsavedChanges } from "./useUnsavedChanges";
type Project = {
  id: string;
  name: string;
  kind: string;
  remote: string | null;
};
type Profile = {
  description: string;
  instructions: string;
  source_id: string | null;
  prompt_ids: string[];
  reference_ids: string[];
  capability_ids: string[];
  projects: Project[];
};
type Draft = Profile & {
  name: string;
  id?: string;
  revision?: string;
  heads?: string[];
};
type Inspection = {
  binding_revision: string;
  projects: { project: Project; path: string | null; state: string }[];
  generations: Record<
    string,
    {
      directory: string;
      source_changed: boolean;
      files_intact: boolean;
      links?: { path: string; target: string; state: string }[];
    }
  >;
};
type Preview = {
  directory: string;
  plan_digest: string;
  resident_instructions: string;
  files: { path: string; bytes: number }[];
  links: { path: string; target: string }[];
  guidance: string;
  skill_count: number;
  reference_count: number;
  launch_plan: { executable: string; args: string[] };
  mcp_ids: string[];
};
const fresh = (): Draft => ({
  name: "",
  description: "",
  instructions: "",
  source_id: null,
  prompt_ids: [],
  reference_ids: [],
  capability_ids: [],
  projects: [],
});
function from(e: Event, entity: Entity): Draft {
  return {
    ...fresh(),
    ...(e.data as Partial<Profile>),
    name: e.name,
    id: entity.id,
    revision: e.revision,
    heads: entity.conflicted ? entity.heads.map((h) => h.revision) : undefined,
  };
}
const states: Record<string, string> = {
  bound: "已绑定",
  unbound: "本机未绑定",
  unavailable: "目录不可用",
  reference_changed: "引用已变，请重新绑定",
};
export function VirtualWorkspace({
  writable,
  admin,
  networkAllowed = false,
  onBusyChange,
  adapters,
  refreshSignal,
  onChange,
  onDirtyChange,
}: {
  writable: boolean;
  admin: boolean;
  networkAllowed?: boolean;
  onBusyChange?: (busy: boolean) => void;
  adapters: Adapter[];
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { confirm, confirmation } = useDiscardConfirmation();
  const [records, setRecords] = useState<Entity[]>([]),
    [selected, setSelected] = useState<string | null>(null),
    [draft, setDraft] = useState<Draft | null>(null);
  const [inspection, setInspection] = useState<Inspection | null>(null),
    [preview, setPreview] = useState<Preview | null>(null);
  const [busy, setBusy] = useState(false),
    [loaded, setLoaded] = useState(false),
    [dirty, setDirty] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState("");
  const [tab, setTab] = useState("context"),
    [agent, setAgent] = useState("codex"),
    [query, setQuery] = useState("");
  const [mapping, setMapping] = useState<{
      id: string;
      path: string;
      expected_revision: string;
      expected_mapping_revision: string;
    } | null>(null),
    [deleteConfirm, setDeleteConfirm] = useState(false);
  useUnsavedChanges(dirty || !!mapping, onDirtyChange);
  useEffect(() => {
    onBusyChange?.(busy);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);
  const workspaces = records.filter(
    (e) => e.kind === "workspace" && !e.heads.every((h) => h.deleted),
  );
  const current = workspaces.find((e) => e.id === selected),
    head = current?.heads[0],
    profile = head?.data as unknown as Profile | undefined;
  const inspectedSource = useRef("");
  async function load() {
    const r = await call<{ entities: Entity[] }>("entity.list", {
      include_deleted: true,
    });
    setRecords(r.entities);
    setLoaded(true);
  }
  useEffect(() => {
    let cancelled = false;
    void call<{ entities: Entity[] }>("entity.list", { include_deleted: true })
      .then((r) => {
        if (!cancelled) {
          setRecords(r.entities);
          setLoaded(true);
        }
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [refreshSignal]);
  useEffect(() => {
    let cancelled = false;
    const source = `${selected}:${head?.revision}:${current?.conflicted}`;
    // A status refresh of the same source must not unmount an in-flight project
    // preparation form and discard its inputs or its pending response.
    if (inspectedSource.current !== source) setInspection(null);
    inspectedSource.current = source;
    setPreview(null);
    if (current && !current.conflicted)
      void call<Inspection>("workspace.inspect", { id: current.id })
        .then((r) => {
          if (!cancelled) setInspection(r);
        })
        .catch((e) => {
          if (!cancelled) setError(String(e));
        });
    return () => {
      cancelled = true;
    };
  }, [selected, head?.revision, current?.conflicted, refreshSignal]);
  async function act(fn: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function discard() {
    if ((dirty || mapping) && !(await confirm("放弃尚未保存的工作区修改？")))
      return false;
    setDirty(false);
    setMapping(null);
    return true;
  }
  async function pick(id: string | null) {
    if (!(await discard())) return;
    setSelected(id);
    setDraft(null);
    setPreview(null);
    setDeleteConfirm(false);
    setError("");
    setNotice("");
    setTab("context");
  }
  function patch(values: Partial<Draft>) {
    setDraft((d) => (d ? { ...d, ...values } : d));
    setDirty(true);
  }
  async function save() {
    if (!draft) return;
    const { id, revision, heads, name, ...data } = draft;
    const saved = await call<Entity>(
      id ? (heads ? "entity.resolve" : "entity.update") : "entity.create",
      id
        ? {
            id,
            ...(heads
              ? { expected_heads: heads }
              : { expected_revision: revision }),
            name,
            data,
          }
        : { kind: "workspace", name, data },
    );
    setDirty(false);
    setDraft(null);
    setSelected(saved.id);
    await load();
    await onChange();
    setNotice("工作区已保存。生成本机目录后，即可在 agent 中打开。");
  }
  function binding(
    field: "prompt_ids" | "reference_ids" | "capability_ids",
    kind: string,
    title: string,
  ) {
    if (!draft) return null;
    const choices = records.filter(
      (e) =>
        e.kind === kind &&
        !e.heads.every((h) => h.deleted) &&
        (kind !== "capability" || e.heads[0].data.capability_type === "skill"),
    );
    const missing = draft[field].filter(
      (id) => !choices.some((e) => e.id === id),
    );
    return (
      <fieldset className="workspace-bindings">
        <legend>{title}</legend>
        {!choices.length && !missing.length && (
          <p className="help">还没有可关联的内容，可先保存工作区。</p>
        )}
        {[
          ...choices.map((e) => ({
            id: e.id,
            name: e.heads[0].name,
            conflicted: e.conflicted,
          })),
          ...missing.map((id) => ({
            id,
            name: `失效关联 ${id}`,
            conflicted: true,
          })),
        ].map((e) => (
          <label className="binding-choice" key={e.id}>
            <input
              type="checkbox"
              checked={draft[field].includes(e.id)}
              onChange={(v) =>
                patch({
                  [field]: v.target.checked
                    ? [...draft[field], e.id]
                    : draft[field].filter((id) => id !== e.id),
                })
              }
            />
            <span>
              {e.name}
              {e.conflicted ? " · 需修复" : ""}
            </span>
          </label>
        ))}
      </fieldset>
    );
  }
  const generation = inspection?.generations[agent];
  async function copy(text: string) {
    await navigator.clipboard.writeText(text);
    setNotice("已复制。");
  }
  const quote = (s: string) => `'${s.replaceAll("'", "'\\''")}'`;
  return (
    <>
      {confirmation}
      <div className="page-heading">
        <PageTitle
          title="工作区"
          help="组织指令、项目引用与技能，在同一个工作上下文里使用 agent。"
        />
        <button
          className="primary"
          disabled={!writable || busy || !loaded}
          onClick={async () => {
            if (!(await discard())) return;
            setDraft(fresh());
            setSelected(null);
            setPreview(null);
          }}
        >
          <Icon name="plus" size={14} />
          新建工作区
        </button>
      </div>
      {error && (
        <p role="alert" className="notice error">
          {error}
        </p>
      )}
      {notice && (
        <p role="status" className="notice">
          {notice}
        </p>
      )}
      <div className="entity-workspace virtual-workspace">
        <section className="entity-list">
          <h2>
            全部工作区 <span>{workspaces.length}</span>
          </h2>
          <input
            className="identity-search"
            aria-label="搜索工作区"
            placeholder="搜索工作区…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {loaded && !workspaces.length && (
            <div className="empty">
              <span>
                <Icon name="workspace" size={22} />
              </span>
              <h3>创建一个工作上下文</h3>
              <p>可以是日常对话、一个产品，或横跨多个项目的工作。</p>
            </div>
          )}
          {workspaces
            .filter((e) =>
              e.heads.some((h) =>
                h.name.toLowerCase().includes(query.toLowerCase()),
              ),
            )
            .map((e) => (
              <button
                key={e.id}
                className={`entity-row ${selected === e.id ? "selected" : ""}`}
                disabled={busy}
                onClick={() => pick(e.id)}
              >
                <div>
                  <strong>{e.heads[0].name}</strong>
                  <small>
                    {String(e.heads[0].data.description || "未添加说明")}
                  </small>
                </div>
                <span className="badge">
                  {e.conflicted
                    ? "待合并"
                    : `${((e.heads[0].data.projects as Project[]) ?? []).length} 项目`}
                </span>
              </button>
            ))}
        </section>
        <section className="detail">
          {draft ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void act(save);
              }}
            >
              <fieldset className="identity-editor" disabled={busy}>
                <h2>
                  {draft.id
                    ? draft.heads
                      ? "整理并发版本"
                      : "编辑工作区"
                    : "新建工作区"}
                </h2>
                <label>
                  工作区名称
                  <input
                    required
                    maxLength={256}
                    value={draft.name}
                    onChange={(e) => patch({ name: e.target.value })}
                    placeholder="例如 WorkSpace_Chat"
                  />
                </label>
                <label>
                  简短说明
                  <input
                    value={draft.description}
                    onChange={(e) => patch({ description: e.target.value })}
                    placeholder="这个工作区用于什么"
                  />
                </label>
                <label>
                  身份或预设
                  <select
                    value={draft.source_id ?? ""}
                    onChange={(e) =>
                      patch({ source_id: e.target.value || null })
                    }
                  >
                    <option value="">只使用工作区指令</option>
                    {records
                      .filter(
                        (e) =>
                          ["identity", "preset"].includes(e.kind) &&
                          !e.heads.every((h) => h.deleted),
                      )
                      .map((e) => (
                        <option key={e.id} value={e.id} disabled={e.conflicted}>
                          {e.kind === "identity" ? "身份" : "预设"} ·{" "}
                          {e.heads[0].name}
                          {e.conflicted ? " · 待合并" : ""}
                        </option>
                      ))}
                    {draft.source_id &&
                      !records.some(
                        (e) =>
                          e.id === draft.source_id &&
                          !e.heads.every((h) => h.deleted),
                      ) && (
                        <option value={draft.source_id}>
                          失效来源 · {draft.source_id}
                        </option>
                      )}
                  </select>
                </label>
                <label>
                  工作区指令
                  <textarea
                    rows={8}
                    value={draft.instructions}
                    onChange={(e) => patch({ instructions: e.target.value })}
                    placeholder="工作目标、约定、协作方式。References 正文按需读取。"
                  />
                </label>
                {binding("prompt_ids", "prompt", "常驻提示词")}
                {binding("reference_ids", "reference", "按需 References")}
                {binding("capability_ids", "capability", "工作区 skills")}
                <fieldset className="workspace-project-editor">
                  <legend>关联项目</legend>
                  <p className="help">
                    保存 Git/SVN 的 HTTPS 引用；本机源码路径在保存后单独绑定。
                  </p>
                  {draft.projects.map((p, i) => (
                    <div className="workspace-project-fields" key={p.id}>
                      <label>
                        项目名称 {i + 1}
                        <input
                          required
                          value={p.name}
                          onChange={(e) =>
                            patch({
                              projects: draft.projects.map((q) =>
                                q.id === p.id
                                  ? { ...q, name: e.target.value }
                                  : q,
                              ),
                            })
                          }
                        />
                      </label>
                      <label>
                        项目类型 {i + 1}
                        <select
                          value={p.kind}
                          onChange={(e) =>
                            patch({
                              projects: draft.projects.map((q) =>
                                q.id === p.id
                                  ? {
                                      ...q,
                                      kind: e.target.value,
                                      remote:
                                        e.target.value === "local"
                                          ? null
                                          : (q.remote ?? ""),
                                    }
                                  : q,
                              ),
                            })
                          }
                        >
                          <option value="git">Git</option>
                          <option value="svn">SVN</option>
                          <option value="local">仅本地目录</option>
                        </select>
                      </label>
                      {p.kind !== "local" && (
                        <label className="project-remote">
                          仓库引用 {i + 1}
                          <input
                            required
                            value={p.remote ?? ""}
                            placeholder="https://github.com/owner/repo.git"
                            onChange={(e) =>
                              patch({
                                projects: draft.projects.map((q) =>
                                  q.id === p.id
                                    ? { ...q, remote: e.target.value }
                                    : q,
                                ),
                              })
                            }
                          />
                        </label>
                      )}
                      <button
                        type="button"
                        onClick={() =>
                          patch({
                            projects: draft.projects.filter(
                              (q) => q.id !== p.id,
                            ),
                          })
                        }
                      >
                        移除项目 {i + 1}
                      </button>
                    </div>
                  ))}
                  <button
                    type="button"
                    disabled={draft.projects.length >= 32}
                    onClick={() =>
                      patch({
                        projects: [
                          ...draft.projects,
                          {
                            id: crypto.randomUUID(),
                            name: "",
                            kind: "git",
                            remote: "",
                          },
                        ],
                      })
                    }
                  >
                    <Icon name="plus" size={14} />
                    添加项目引用
                  </button>
                </fieldset>
                <div className="actions">
                  <button
                    type="submit"
                    className="primary"
                    disabled={!writable || !draft.name.trim()}
                  >
                    保存工作区
                  </button>
                  <button
                    type="button"
                    onClick={async () => {
                      if (await discard()) setDraft(null);
                    }}
                  >
                    取消编辑
                  </button>
                </div>
              </fieldset>
            </form>
          ) : current && head && profile ? (
            <>
              <div className="detail-title">
                <div>
                  <span className="eyebrow">虚拟工作区</span>
                  <h2>{head.name}</h2>
                  <p className="help">
                    {profile.description || "尚未添加说明"}
                  </p>
                </div>
                <div className="actions">
                  <button
                    disabled={!writable || busy}
                    onClick={async () => {
                      if (!(await discard())) return;
                      setDraft(from(head, current));
                    }}
                  >
                    编辑工作区
                  </button>
                  <button
                    disabled={!writable || busy || current.conflicted}
                    onClick={() => setDeleteConfirm(true)}
                  >
                    删除
                  </button>
                </div>
              </div>
              {deleteConfirm && (
                <div className="notice">
                  <p>删除工作区定义，保留本机生成目录和所有关联项目源码。</p>
                  <div className="actions">
                    <button
                      disabled={busy}
                      onClick={() =>
                        void act(async () => {
                          await call("entity.delete", {
                            id: current.id,
                            expected_revision: head.revision,
                          });
                          setDeleteConfirm(false);
                          setSelected(null);
                          await load();
                          await onChange();
                        })
                      }
                    >
                      确认删除工作区
                    </button>
                    <button onClick={() => setDeleteConfirm(false)}>
                      取消删除
                    </button>
                  </div>
                </div>
              )}
              {current.conflicted ? (
                <div className="notice">
                  <p>
                    存在 {current.heads.length}{" "}
                    个并发版本。选择一个作为编辑起点，整理后显式合并。
                  </p>
                  {current.heads.map((h, i) => (
                    <details key={h.revision}>
                      <summary>
                        版本 {i + 1} · {h.name}
                        {h.deleted ? " · 已删除" : ""}
                      </summary>
                      <pre>{JSON.stringify(h.data, null, 2)}</pre>
                      <button
                        disabled={!writable || busy}
                        onClick={() => setDraft(from(h, current))}
                      >
                        以版本 {i + 1} 整理
                      </button>
                    </details>
                  ))}
                </div>
              ) : (
                <>
                  <Tabs
                    label="工作区详情"
                    value={tab}
                    items={[
                      { value: "context", label: "工作上下文" },
                      { value: "projects", label: "关联项目" },
                      { value: "open", label: "在 agent 中使用" },
                    ]}
                    disabled={busy}
                    onChange={async (t) => {
                      if (await discard()) {
                        setTab(t);
                        setPreview(null);
                      }
                    }}
                  />
                  {tab === "context" && (
                    <div className="workspace-context">
                      <section>
                        <h3>工作区指令</h3>
                        {profile.instructions ? (
                          <pre className="workspace-prose">
                            {profile.instructions}
                          </pre>
                        ) : (
                          <p className="help">尚未添加工作区指令。</p>
                        )}
                      </section>
                      <div className="workspace-summary">
                        <div>
                          <span>身份 / 预设</span>
                          <strong>
                            {profile.source_id
                              ? (records.find((e) => e.id === profile.source_id)
                                  ?.heads[0].name ?? "来源失效")
                              : "未选择"}
                          </strong>
                        </div>
                        <div>
                          <span>常驻提示词</span>
                          <strong>{profile.prompt_ids?.length ?? 0}</strong>
                        </div>
                        <div>
                          <span>References</span>
                          <strong>{profile.reference_ids?.length ?? 0}</strong>
                        </div>
                        <div>
                          <span>额外 skills</span>
                          <strong>{profile.capability_ids?.length ?? 0}</strong>
                        </div>
                      </div>
                      <p className="help">
                        预设或身份的资源一并组合；References 和 skills
                        只提供入口，正文按需读取。
                      </p>
                      <SourceFile id={current.id} revision={head.revision} />
                    </div>
                  )}
                  {tab === "projects" && (
                    <div className="workspace-projects">
                      <HelpTip label="项目引用">
                        项目引用可同步，本机位置仅保存在执行设备。工作区引用源码，不保存源码副本；克隆和软链接需明确操作。
                      </HelpTip>
                      {!(profile.projects ?? []).length && (
                        <div className="empty">
                          <h3>可以不关联项目</h3>
                          <p>日常聊天、研究或规划同样可以使用工作区。</p>
                        </div>
                      )}
                      {inspection?.projects.map((v) => (
                        <article
                          className="workspace-project-card"
                          key={v.project.id}
                        >
                          <div className="detail-title">
                            <div>
                              <h3>{v.project.name}</h3>
                              <small>
                                {v.project.kind === "local"
                                  ? "仅本地目录"
                                  : v.project.remote}
                              </small>
                            </div>
                            <span className="badge">{states[v.state]}</span>
                          </div>
                          <p className="workspace-local-path">
                            {v.path ?? "这台设备尚未绑定源码位置"}
                          </p>
                          {v.state === "bound" && (
                            <p className="help">
                              生成工作区后，会通过 <code>projects/</code>{" "}
                              软链接访问该源码。
                            </p>
                          )}
                          {mapping?.id === v.project.id ? (
                            <ProjectSetup
                              workspaceId={current.id}
                              project={v.project}
                              initialPath={mapping.path}
                              expectedRevision={mapping.expected_revision}
                              expectedMappingRevision={
                                mapping.expected_mapping_revision
                              }
                              networkAllowed={networkAllowed}
                              onBusyChange={setBusy}
                              onCancel={() => setMapping(null)}
                              onComplete={(result) => {
                                setInspection(result as Inspection);
                                setMapping(null);
                                setPreview(null);
                                setNotice(
                                  "源码位置已准备。生成或重新生成工作区后，将建立项目软链接。",
                                );
                              }}
                            />
                          ) : (
                            <div className="actions">
                              <button
                                disabled={!writable || !admin || busy}
                                onClick={async () => {
                                  if (await discard())
                                    setMapping({
                                      id: v.project.id,
                                      path: v.path ?? "",
                                      expected_revision: head.revision,
                                      expected_mapping_revision:
                                        inspection.binding_revision,
                                    });
                                }}
                              >
                                绑定本机目录
                              </button>
                              {v.path && (
                                <button
                                  disabled={!writable || !admin || busy}
                                  onClick={() =>
                                    void act(async () => {
                                      setInspection(
                                        await call<Inspection>(
                                          "workspace.map_project",
                                          {
                                            id: current.id,
                                            expected_revision: head.revision,
                                            expected_mapping_revision:
                                              inspection.binding_revision,
                                            project_id: v.project.id,
                                          },
                                        ),
                                      );
                                      setPreview(null);
                                    })
                                  }
                                >
                                  解除本机绑定
                                </button>
                              )}
                            </div>
                          )}
                        </article>
                      ))}
                    </div>
                  )}
                  {tab === "open" && (
                    <div className="workspace-open">
                      <label>
                        使用的 agent
                        <select
                          value={agent}
                          disabled={busy}
                          onChange={(e) => {
                            setAgent(e.target.value);
                            setPreview(null);
                          }}
                        >
                          {adapters.map((a) => (
                            <option key={a.id} value={a.id}>
                              {a.name}
                            </option>
                          ))}
                        </select>
                      </label>
                      <p className="help">
                        生成独立的本机目录，供 agent
                        作为工作区打开。不会改全局身份文件、切换账号或自动启动会话。
                      </p>
                      {generation && (
                        <div className="workspace-generated">
                          <h3>
                            {generation.source_changed
                              ? "内容已变化，可以生成新版本"
                              : generation.files_intact
                                ? "本机目录已生成"
                                : "生成目录或项目链接需要检查"}
                          </h3>
                          <code>{generation.directory}</code>
                          {!!generation.links?.length && (
                            <details>
                              <summary>
                                项目链接 · {generation.links.length}
                              </summary>
                              {generation.links.map((link) => (
                                <div
                                  className="workspace-source-link"
                                  key={link.path}
                                >
                                  <code>{link.path}</code>
                                  <span>→</span>
                                  <div>
                                    <code>{link.target}</code>
                                    <small className="help">
                                      {(
                                        {
                                          ready: "可访问",
                                          missing: "链接缺失",
                                          changed: "链接被修改",
                                          replaced: "链接被替换",
                                          source_missing:
                                            "源码目录已移动或删除",
                                          unsafe: "路径需要重新确认",
                                        } as Record<string, string>
                                      )[link.state] ?? link.state}
                                    </small>
                                  </div>
                                </div>
                              ))}
                            </details>
                          )}
                          <div className="actions">
                            <button
                              disabled={busy}
                              onClick={() =>
                                void act(() => copy(generation.directory))
                              }
                            >
                              复制目录
                            </button>
                            <button
                              disabled={
                                !admin ||
                                busy ||
                                !generation.files_intact ||
                                remoteExecution()
                              }
                              onClick={() =>
                                void act(async () => {
                                  await call("workspace.reveal", {
                                    id: current.id,
                                    target_agent: agent,
                                  });
                                  setNotice(
                                    "已请求打开文件夹。在 agent 中选择这个目录即可开始。",
                                  );
                                })
                              }
                            >
                              {remoteExecution()
                                ? "远程目录 · 请复制路径"
                                : "打开文件夹"}
                            </button>
                          </div>
                        </div>
                      )}
                      <button
                        className="primary"
                        disabled={!admin || busy || !inspection}
                        onClick={() =>
                          void act(async () =>
                            setPreview(
                              await call<Preview>("workspace.preview", {
                                id: current.id,
                                target_agent: agent,
                              }),
                            ),
                          )
                        }
                      >
                        预览工作区
                      </button>
                      {preview && (
                        <div className="workspace-preview">
                          <h3>
                            将提供给{" "}
                            {adapters.find((a) => a.id === agent)?.name}
                          </h3>
                          <HelpTip label="工作区生成">
                            {preview.guidance}
                          </HelpTip>
                          <p>
                            {preview.skill_count} 个 skills ·{" "}
                            {preview.reference_count} 份 References ·
                            项目源码留在原位置
                          </p>
                          <details>
                            <summary>常驻指令预览</summary>
                            <pre>{preview.resident_instructions}</pre>
                          </details>
                          <details>
                            <summary>生成文件 · {preview.files.length}</summary>
                            {preview.files.map((f) => (
                              <div className="workspace-file" key={f.path}>
                                <code>{f.path}</code>
                                <span>{f.bytes} bytes</span>
                              </div>
                            ))}
                          </details>
                          {preview.links.length > 0 && (
                            <details>
                              <summary>
                                源码软链接 · {preview.links.length}
                              </summary>
                              {preview.links.map((link) => (
                                <div
                                  className="workspace-source-link"
                                  key={link.path}
                                >
                                  <code>{link.path}</code>
                                  <span>→</span>
                                  <code>{link.target}</code>
                                </div>
                              ))}
                              <p className="help">
                                这里的编辑直接修改原项目。软链接不授予 agent
                                额外访问权限。
                              </p>
                            </details>
                          )}
                          {preview.mcp_ids.length > 0 && (
                            <p className="notice">
                              来源关联了 {preview.mcp_ids.length} 个
                              MCP；此版本不会自动安装到工作区。
                            </p>
                          )}
                          <p className="help">
                            生成后在新目录开启会话。更新会生成新版本目录，旧目录和个人新增文件保留。
                          </p>
                          <div className="actions">
                            <button
                              className="primary"
                              disabled={!writable || !admin || busy}
                              onClick={() =>
                                void act(async () => {
                                  const r = await call<Preview>(
                                    "workspace.generate",
                                    {
                                      id: current.id,
                                      target_agent: agent,
                                      plan_digest: preview.plan_digest,
                                    },
                                  );
                                  setInspection(
                                    await call<Inspection>(
                                      "workspace.inspect",
                                      { id: current.id },
                                    ),
                                  );
                                  setPreview(r);
                                  setNotice(
                                    "工作区目录已生成。将此目录作为 agent 的工作区打开即可。",
                                  );
                                })
                              }
                            >
                              生成本机工作区
                            </button>
                            <button
                              disabled={busy}
                              onClick={() =>
                                void act(() =>
                                  copy(
                                    `cd ${quote(preview.directory)} && ${quote(preview.launch_plan.executable)} ${preview.launch_plan.args.map(quote).join(" ")}`,
                                  ),
                                )
                              }
                            >
                              复制 CLI 启动命令
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </>
          ) : (
            <div className="empty">
              <span>
                <Icon name="workspace" size={22} />
              </span>
              <h3>选择一个工作区</h3>
              <p>指令与资源可同步，源码位置各自在设备上绑定。</p>
            </div>
          )}
        </section>
      </div>
    </>
  );
}
