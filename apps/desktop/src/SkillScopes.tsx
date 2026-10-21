import { useEffect, useRef, useState, type ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { call, type Adapter } from "./api";
import { Icon, PageActions, HelpTip } from "./ui";
import { AgentLogo, AgentPicker } from "./AgentBrand";
type Scope = {
  id: string;
  kind: string;
  name: string;
  agent: string;
  profile?: string;
  directory?: string;
  available?: boolean;
  target_id?: string;
  workspace_id?: string;
};
type Row = {
  key: string;
  id?: string;
  revision?: string;
  name: string;
  description: string;
  tags?: string[];
  path?: string;
  origin: string;
  state: string;
  managed: boolean;
  in_library?: boolean;
  toggle_allowed: boolean;
  native_disabled?: boolean;
  inherited_scope?: string;
  update_available?: boolean;
  source?: { type: string; owner?: string; repo?: string };
};
type View = {
  scope: Scope & { reload: string; source_changed?: boolean; intact?: boolean };
  rows: Row[];
  snapshot: string;
  mutation_snapshot?: string;
  issues: { path: string; code: string }[];
  directories: { path: string; origin: string; writable: boolean }[];
  new_workspace_directory?: string;
};
type Import = {
  ticket: string;
  candidates: {
    package: {
      digest: string;
      name: string;
      description: string;
      files: { relative: string; size: number }[];
    };
  }[];
};
type Props = {
  onManageSkill?: (id: string) => void;
  onConfigureAgents?: () => void;
  onOpenWorkspaces?: () => void;
  adapters: Adapter[];
  writable: boolean;
  admin?: boolean;
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onBusyChange?: (busy: boolean) => void;
};
function status(r: Row) {
  return r.native_disabled
    ? r.state === "available"
      ? "已安装 · 原生停用"
      : "原生设置停用"
    : r.state === "available"
      ? "已安装"
      : r.state === "modified"
        ? "外部修改"
        : r.state === "collision"
          ? "目录被占用"
          : "未启用";
}
export function SkillScopes({
  onManageSkill,
  adapters,
  writable,
  admin = false,
  refreshSignal,
  onChange,
  onBusyChange,
  onConfigureAgents,
  onOpenWorkspaces,
}: Props) {
  const [scopes, setScopes] = useState<Scope[]>([]),
    [locationKind, setLocationKind] = useState("target"),
    [targetId, setTargetId] = useState(""),
    [nativeAgent, setNativeAgent] = useState(""),
    [workspaceId, setWorkspaceId] = useState(""),
    [workspaceAgent, setWorkspaceAgent] = useState(""),
    [loadedView, setView] = useState<View | null>(null),
    [inherited, setInherited] = useState(""),
    [selected, setSelected] = useState<Row | null>(null),
    [preview, setPreview] = useState(""),
    [previewLoading, setPreviewLoading] = useState(false),
    [previewError, setPreviewError] = useState(""),
    [query, setQuery] = useState(""),
    [filter, setFilter] = useState("all"),
    [busy, setBusy] = useState(false),
    [loading, setLoading] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState(""),
    [importing, setImporting] = useState<Import | null>(null);
  const previewRequest = useRef(0);
  const initialized = useRef(false);
  const targets = scopes.filter((s) => s.kind === "target");
  const workspaces = [
    ...new Map(
      scopes
        .filter((s) => s.kind === "workspace" && s.workspace_id)
        .map((s) => [s.workspace_id!, { id: s.workspace_id!, name: s.name }]),
    ).values(),
  ];
  const currentAgent = locationKind === "target" ? nativeAgent : workspaceAgent;
  const scopeId =
    locationKind === "target"
      ? (targets.find((s) => s.id === targetId && s.agent === nativeAgent)
          ?.id ?? "")
      : (scopes.find(
          (s) =>
            s.kind === "workspace" &&
            s.workspace_id === workspaceId &&
            s.agent === workspaceAgent,
        )?.id ?? "");
  const currentScope = scopes.find((s) => s.id === scopeId);
  const view = loadedView?.scope.id === scopeId ? loadedView : null;
  const agentTargets = targets.filter((s) => s.agent === currentAgent);
  function chooseKind(kind: string) {
    initialized.current = true;
    setLocationKind(kind);
    setInherited("");
    setNotice("");
  }
  function chooseNativeAgent(agent: string) {
    setNativeAgent(agent);
    setTargetId(targets.find((s) => s.agent === agent)?.id ?? "");
    setInherited("");
    setNotice("");
  }
  function closePreview() {
    previewRequest.current++;
    setSelected(null);
    setPreview("");
    setPreviewError("");
    setPreviewLoading(false);
    setImporting(null);
  }
  useEffect(() => {
    onBusyChange?.(busy);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);
  useEffect(() => {
    let cancel = false;
    void call<{ scopes: Scope[] }>("skill.scopes")
      .then((r) => {
        if (cancel) return;
        setScopes(r.scopes);
        const native = r.scopes.filter((s) => s.kind === "target");
        const workspace = r.scopes.filter((s) => s.kind === "workspace");
        if (!initialized.current) {
          initialized.current = true;
          setLocationKind(
            native.length || !workspace.length ? "target" : "workspace",
          );
        }
        setTargetId((old) =>
          native.some((s) => s.id === old)
            ? old
            : (native.find((s) => !nativeAgent || s.agent === nativeAgent)
                ?.id ?? ""),
        );
        setNativeAgent(
          (old) => old || native[0]?.agent || adapters[0]?.id || "",
        );
        setWorkspaceId((old) =>
          workspace.some((s) => s.workspace_id === old)
            ? old
            : (workspace[0]?.workspace_id ?? ""),
        );
        setWorkspaceAgent(
          (old) =>
            old ||
            workspace.find((s) => s.directory)?.agent ||
            native[0]?.agent ||
            adapters[0]?.id ||
            "",
        );
      })
      .catch((e) => {
        if (!cancel) setError(String(e));
      });
    return () => {
      cancel = true;
    };
  }, [refreshSignal, adapters]);
  useEffect(() => {
    let cancel = false;
    previewRequest.current++;
    setView(null);
    setSelected(null);
    setImporting(null);
    setPreview("");
    setError("");
    setLoading(Boolean(scopeId));
    if (!scopeId) return;
    void call<View>("skill.scope_inspect", {
      scope_id: scopeId,
      ...(inherited ? { inherited_target_id: inherited } : {}),
    })
      .then((v) => {
        if (!cancel) setView(v);
      })
      .catch((e) => {
        if (!cancel) setError(String(e));
      })
      .finally(() => {
        if (!cancel) setLoading(false);
      });
    return () => {
      cancel = true;
    };
  }, [scopeId, refreshSignal, inherited]);
  async function refresh() {
    if (!scopeId) return;
    setBusy(true);
    setError("");
    try {
      setView(
        await call<View>("skill.scope_inspect", {
          scope_id: scopeId,
          ...(inherited ? { inherited_target_id: inherited } : {}),
        }),
      );
      setSelected(null);
      setPreview("");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function toggle(row: Row, update = false) {
    if (!view || !row.id || !row.revision) return;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const v = await call<View>("skill.scope_toggle", {
        scope_id: scopeId,
        id: row.id,
        enabled: update || row.state !== "available",
        snapshot: view.mutation_snapshot ?? view.snapshot,
        expected_revision: row.revision,
      });
      setView(
        inherited
          ? await call<View>("skill.scope_inspect", {
              scope_id: scopeId,
              inherited_target_id: inherited,
            })
          : v,
      );
      setSelected(null);
      setPreview("");
      setNotice(
        v.new_workspace_directory
          ? "已生成新的工作区版本。请在下方新目录开启 agent，旧目录保留。"
          : update
            ? "已更新这个范围中的 Skill 链接。运行中的会话可能需要重新打开。"
            : row.state === "available"
              ? "已停用。仓库和原始来源保留；已运行的会话可能需要重新打开。"
              : "已启用。原生目录已更新；请在 agent 中刷新 Skills，必要时重新打开会话。",
      );
      await onChange();
    } catch (e) {
      setError(String(e));
      try {
        setView(
          await call<View>("skill.scope_inspect", {
            scope_id: scopeId,
            ...(inherited ? { inherited_target_id: inherited } : {}),
          }),
        );
      } catch {}
    } finally {
      setBusy(false);
    }
  }
  async function read(row: Row) {
    const request = ++previewRequest.current;
    setPreviewLoading(true);
    setSelected(row);
    setPreview("");
    setImporting(null);
    setPreviewError("");
    try {
      const r = await call<{ content?: string }>("skill.scope_read", {
        scope_id: scopeId,
        key: row.key,
        ...(inherited ? { inherited_target_id: inherited } : {}),
      });
      if (previewRequest.current === request)
        setPreview(r.content ?? "这个文件无法作为文本预览。");
    } catch (e) {
      if (previewRequest.current === request) setPreviewError(String(e));
    } finally {
      if (previewRequest.current === request) setPreviewLoading(false);
    }
  }
  async function importPreview(row: Row) {
    previewRequest.current++;
    setBusy(true);
    setSelected(row);
    setPreviewLoading(true);
    setPreviewError("");
    setPreview("");
    setError("");
    try {
      setImporting(
        await call<Import>("skill.scope_import_preview", {
          scope_id: scopeId,
          key: row.key,
          ...(inherited ? { inherited_target_id: inherited } : {}),
        }),
      );
    } catch (e) {
      setPreviewError(String(e));
    } finally {
      setPreviewLoading(false);
      setBusy(false);
    }
  }
  async function confirmImport() {
    if (!importing) return;
    setBusy(true);
    setError("");
    try {
      await call("skill.import", {
        ticket: importing.ticket,
        package_digest: importing.candidates[0].package.digest,
        confirm_import: true,
      });
      setImporting(null);
      closePreview();
      setView(
        await call<View>("skill.scope_inspect", {
          scope_id: scopeId,
          ...(inherited ? { inherited_target_id: inherited } : {}),
        }),
      );
      setNotice(
        "完整文件已收录到仓库。原生目录保持原样，尚未接管。可在其他实例或工作区启用。",
      );
      await onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  const visible =
    view?.rows.filter(
      (r) =>
        `${r.name} ${r.description} ${r.origin} ${(r.tags ?? []).join(" ")}`
          .toLowerCase()
          .includes(query.toLowerCase()) &&
        (filter === "all" ||
          (filter === "available" && r.state === "available") ||
          (filter === "managed" && r.managed) ||
          (filter === "disabled" && r.state === "disabled")),
    ) ?? [];
  return (
    <section className="skill-scopes">
      <PageActions>
        <HelpTip label="Skill 安装">
          已安装包含 agent 原有的 Skill；Continuo
          管理表示已纳入启停管理。安装位置和启停选择保存在执行设备。
        </HelpTip>
        <button
          className="secondary"
          disabled={busy || loading || !scopeId}
          onClick={() => void refresh()}
        >
          <Icon name="refresh" /> 刷新目录
        </button>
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
      <div className="skill-scope-layout">
        <aside className="scope-sidebar" aria-label="安装位置选择">
          <div
            className="scope-location-types"
            role="tablist"
            aria-label="安装位置类型"
          >
            {[
              ["target", "实例"],
              ["workspace", "工作区"],
            ].map(([kind, name]) => (
              <button
                type="button"
                role="tab"
                key={kind}
                aria-selected={locationKind === kind}
                aria-controls={`skill-location-${kind}`}
                disabled={busy}
                onClick={() => chooseKind(kind)}
              >
                {name}
              </button>
            ))}
          </div>
          <div role="tabpanel" id={`skill-location-${locationKind}`}>
            {locationKind === "target" ? (
              <>
                <div className="scope-group scope-agent-group">
                  <h2>Agent</h2>
                  <AgentPicker
                    adapters={adapters}
                    value={nativeAgent}
                    disabled={busy}
                    label="选择实例所属 agent"
                    onChange={chooseNativeAgent}
                  />
                </div>
                <div className="scope-group">
                  <h2>实例 / profile</h2>
                  {targets
                    .filter((s) => s.agent === nativeAgent)
                    .map((s) => (
                      <button
                        type="button"
                        key={s.id}
                        className={
                          targetId === s.id
                            ? "scope-item selected"
                            : "scope-item"
                        }
                        aria-pressed={targetId === s.id}
                        disabled={busy}
                        onClick={() => {
                          setTargetId(s.id);
                          setInherited("");
                          setNotice("");
                        }}
                      >
                        <AgentLogo agent={s.agent} size={19} />
                        <span>
                          <strong>{s.name}</strong>
                          <small>{s.profile}</small>
                        </span>
                      </button>
                    ))}
                  {!targets.some((s) => s.agent === nativeAgent) && (
                    <p className="help scope-empty">暂无实例</p>
                  )}
                </div>
              </>
            ) : (
              <div className="scope-group scope-workspace-group">
                <h2>工作区</h2>
                {workspaces.map((w) => (
                  <button
                    type="button"
                    key={w.id}
                    className={
                      workspaceId === w.id
                        ? "scope-item selected"
                        : "scope-item"
                    }
                    aria-pressed={workspaceId === w.id}
                    disabled={busy}
                    onClick={() => {
                      setWorkspaceId(w.id);
                      setInherited("");
                      setNotice("");
                    }}
                  >
                    <Icon name="workspace" />
                    <span>
                      <strong>{w.name}</strong>
                      <small>共享指令、项目与 Skills</small>
                    </span>
                  </button>
                ))}
                {!workspaces.length && (
                  <p className="help scope-empty">暂无工作区</p>
                )}
              </div>
            )}
          </div>
        </aside>
        <div className="scope-content">
          {currentScope && (
            <>
              <div className="scope-summary">
                <div>
                  <span className="scope-context-label">
                    {currentScope.kind === "workspace" ? (
                      <>
                        <Icon name="workspace" size={15} /> 虚拟工作区
                      </>
                    ) : (
                      <>
                        <AgentLogo agent={currentScope.agent} size={16} />{" "}
                        {
                          adapters.find((a) => a.id === currentScope.agent)
                            ?.name
                        }{" "}
                        · {currentScope.profile}
                      </>
                    )}
                  </span>
                  <h2>{currentScope.name}</h2>
                </div>
                <div className="scope-counts">
                  <span>
                    <b>
                      {view
                        ? view.rows.filter((r) => r.state === "available")
                            .length
                        : "—"}
                    </b>
                    已安装
                  </span>
                  <span>
                    <b>
                      {view ? view.rows.filter((r) => r.managed).length : "—"}
                    </b>
                    Continuo 管理
                  </span>
                </div>
              </div>
              {currentScope.kind === "workspace" && (
                <section
                  className="workspace-agent-installations"
                  aria-label="工作区的 agent 安装"
                >
                  <div>
                    <span>
                      查看安装{" "}
                      <HelpTip label="工作区 Skill">
                        工作区内容共用，启停操作只调整当前 agent 的安装。
                      </HelpTip>
                    </span>
                    <AgentPicker
                      inline
                      adapters={adapters}
                      value={workspaceAgent}
                      disabled={busy}
                      label="查看工作区的 agent 安装"
                      onChange={(agent) => {
                        setWorkspaceAgent(agent);
                        setInherited("");
                        setNotice("");
                      }}
                    />
                  </div>
                </section>
              )}
            </>
          )}

          {loading ? (
            <div className="empty scope-placeholder">正在读取安装目录…</div>
          ) : !view ? (
            <div className="empty scope-placeholder">
              <Icon name="agents" />
              <h2>{locationKind === "target" ? "选择实例" : "选择工作区"}</h2>
              <p>
                {locationKind === "target"
                  ? "先添加一个 agent 实例。"
                  : "先创建一个工作区。"}
              </p>
              {locationKind === "target" && onConfigureAgents && (
                <button className="secondary" onClick={onConfigureAgents}>
                  配置本机 Agent
                </button>
              )}
              {locationKind === "workspace" && onOpenWorkspaces && (
                <button className="secondary" onClick={onOpenWorkspaces}>
                  管理工作区
                </button>
              )}
            </div>
          ) : (
            <>
              <div className="scope-location">
                <Icon name="workspace" />
                <code>
                  {view.scope.directory || "启用 Skill 时生成工作区目录"}
                </code>
              </div>
              {view.scope.source_changed && (
                <p className="scope-status-note">
                  工作区真源有更新。下一次启停会根据最新内容生成新的工作区版本。
                </p>
              )}
              {view.scope.kind === "workspace" &&
                agentTargets.some((s) => s.kind === "target") && (
                  <label className="scope-inheritance">
                    同时查看实例级 Skill
                    <select
                      aria-label="同时查看实例级 Skill"
                      value={inherited}
                      disabled={busy}
                      onChange={(e) => setInherited(e.target.value)}
                    >
                      <option value="">只查看工作区</option>
                      {agentTargets
                        .filter((s) => s.kind === "target")
                        .map((s) => (
                          <option key={s.id} value={s.target_id}>
                            {s.name} · {s.profile}
                          </option>
                        ))}
                    </select>
                  </label>
                )}
              <div className="scope-toolbar">
                <input
                  aria-label="搜索范围中的 Skill"
                  placeholder="搜索 Skill 名称或说明"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
                <select
                  aria-label="Skill 状态筛选"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                >
                  <option value="all">全部 Skill</option>
                  <option value="available">已安装</option>
                  <option value="managed">Continuo 管理</option>
                  <option value="disabled">未启用</option>
                </select>
              </div>
              <div className="scope-table" aria-label="Skill 安装列表">
                <div className="scope-table-heading">
                  <span>Skill / 来源</span>
                  <span>安装状态</span>
                  <span>管理关系</span>
                  <span>操作</span>
                </div>
                {visible.map((row) => (
                  <div className="scope-skill-row" key={row.key}>
                    <button
                      className="scope-skill-name"
                      aria-label={`预览 ${row.name}`}
                      onClick={() => void read(row)}
                      disabled={busy}
                    >
                      <strong>{row.name}</strong>
                      {row.description && <span>{row.description}</span>}
                      {(row.inherited_scope ||
                        row.source?.type === "github") && (
                        <small>
                          {row.inherited_scope ? row.origin : ""}
                          {row.source?.type === "github"
                            ? `${row.inherited_scope ? " · " : ""}${row.source.owner}/${row.source.repo}`
                            : ""}
                        </small>
                      )}
                      {!!row.tags?.length && (
                        <span className="skill-tags">
                          {row.tags.map((tag) => (
                            <span key={tag} className="skill-tag">
                              {tag}
                            </span>
                          ))}
                        </span>
                      )}
                    </button>
                    <span
                      className={`scope-state ${row.state === "available" && !row.native_disabled ? "is-on" : ""}`}
                    >
                      {status(row)}
                    </span>
                    <span className="scope-management">
                      {row.managed ? (
                        <>
                          <Icon name="capability" />
                          Continuo 管理
                        </>
                      ) : row.in_library ? (
                        "仓库 · 未启用"
                      ) : (
                        "外部 Skill"
                      )}
                    </span>
                    <div className="scope-row-actions">
                      {row.inherited_scope ? (
                        <button
                          className="secondary compact"
                          disabled={busy}
                          onClick={() => {
                            setInherited("");
                            const target = targets.find(
                              (s) => s.id === row.inherited_scope,
                            );
                            if (target) {
                              setLocationKind("target");
                              setNativeAgent(target.agent);
                              setTargetId(target.id);
                            }
                          }}
                        >
                          在实例调整
                        </button>
                      ) : row.id ? (
                        <button
                          role="switch"
                          aria-checked={
                            row.state === "available" && !row.native_disabled
                          }
                          aria-label={`${row.state === "available" ? "停用" : "启用"} ${row.name}`}
                          className="skill-toggle"
                          disabled={
                            busy || !writable || !admin || !row.toggle_allowed
                          }
                          onClick={() => void toggle(row)}
                        >
                          <span />
                          {row.state === "available" ? "停用" : "启用"}
                        </button>
                      ) : (
                        <button
                          className="secondary compact"
                          disabled={busy || !writable || !admin}
                          onClick={() => void importPreview(row)}
                        >
                          收录
                        </button>
                      )}
                    </div>
                    {row.update_available && (
                      <div className="scope-row-note scope-update-note">
                        <span>仓库有新版本，当前仍使用已应用版本。</span>
                        <button
                          className="secondary compact"
                          disabled={
                            busy || !writable || !admin || !row.toggle_allowed
                          }
                          onClick={() => void toggle(row, true)}
                        >
                          更新安装
                        </button>
                      </div>
                    )}
                    {row.native_disabled && (
                      <p className="scope-row-note">
                        这个 Skill 在原生设置中被停用，需先调整原生设置。
                      </p>
                    )}
                    {(row.state === "collision" ||
                      row.state === "modified") && (
                      <p className="scope-row-note">
                        {row.state === "collision"
                          ? "同名原生目录已存在，保留外部文件。"
                          : "链接已被外部修改，请先确认后再操作。"}
                      </p>
                    )}
                  </div>
                ))}
                {!visible.length && (
                  <div className="empty scope-no-rows">
                    {query || filter !== "all"
                      ? "没有匹配的 Skill。"
                      : "这里还没有 Skill。在仓库添加后，可在这里直接启用。"}
                  </div>
                )}
              </div>
              <details className="scope-directory-details">
                <summary>安装位置与管理说明</summary>
                <ul>
                  {view.directories.map((d) => (
                    <li key={d.path}>
                      <span>{d.origin}</span>
                      <code>{d.path}</code>
                    </li>
                  ))}
                </ul>
                <p>
                  “已安装”表示在这个安装位置找到了 Skill
                  文件或链接，当前会话是否已经加载尚未验证。插件、账号同步 Skill
                  和未配置的额外目录不在本次扫描范围内。
                </p>
                <p>
                  {view.scope.kind === "workspace"
                    ? "工作区启停会生成新目录；旧会话继续使用原目录。实例级 Skill 可在对应实例范围查看。"
                    : "启停更新原生目录，不会自动重启 agent。当前会话仍可能保留已读取内容。"}
                </p>
                <p>
                  “Continuo
                  管理”表示有对应的安装记录或启停设置。仅在仓库保存了同名
                  Skill，不会自动接管外部文件；停用后，管理记录仍保留。
                </p>
                {view.issues.length > 0 && (
                  <p>
                    有 {view.issues.length}{" "}
                    个目录或文件未能完整读取，请刷新或检查目录权限。
                  </p>
                )}
              </details>
            </>
          )}
        </div>
      </div>
      {selected && (
        <PreviewDialog key={selected.key} onClose={closePreview} busy={busy}>
          <header>
            <div>
              <span className="eyebrow">只读预览 · {selected.origin}</span>
              <h2>{selected.name}</h2>
            </div>
            <div className="scope-preview-controls">
              {selected.id && onManageSkill && (
                <button
                  className="secondary"
                  disabled={busy}
                  onClick={() => {
                    closePreview();
                    onManageSkill(selected.id!);
                  }}
                >
                  管理标签与版本
                </button>
              )}
              <button
                disabled={busy}
                className="secondary"
                onClick={closePreview}
              >
                关闭预览
              </button>
            </div>
          </header>
          <div className="scope-preview-body">
            {selected.path && (
              <code className="scope-preview-path">
                {selected.path}/SKILL.md
              </code>
            )}
            {!!selected.tags?.length && (
              <div className="skill-tags">
                {selected.tags.map((tag) => (
                  <span className="skill-tag" key={tag}>
                    {tag}
                  </span>
                ))}
              </div>
            )}
            {previewLoading ? (
              <p className="help" role="status">
                正在读取 Skill…
              </p>
            ) : previewError ? (
              <p className="error" role="alert">
                {previewError}
              </p>
            ) : importing ? (
              <div>
                <p>
                  收录完整包，共 {importing.candidates[0].package.files.length}{" "}
                  个文件。原生目录保留，收录不会自动接管。
                </p>
                <ul className="scope-import-files">
                  {importing.candidates[0].package.files.map((f) => (
                    <li key={f.relative}>
                      <code>{f.relative}</code>
                      <span>{f.size} B</span>
                    </li>
                  ))}
                </ul>
                <div className="actions">
                  <button disabled={busy} onClick={() => void confirmImport()}>
                    确认收录
                  </button>
                  <button
                    disabled={busy}
                    className="secondary"
                    onClick={closePreview}
                  >
                    取消收录
                  </button>
                </div>
              </div>
            ) : (
              <article className="skill-markdown">
                <ReactMarkdown
                  skipHtml
                  remarkPlugins={[remarkGfm]}
                  components={{
                    img: ({ alt }) => <span>[图片：{alt}]</span>,
                    a: ({ children }) => <span>{children}</span>,
                  }}
                >
                  {preview.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n/, "")}
                </ReactMarkdown>
              </article>
            )}
          </div>
        </PreviewDialog>
      )}
    </section>
  );
}

function PreviewDialog({
  children,
  onClose,
  busy,
}: {
  children: ReactNode;
  onClose: () => void;
  busy: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const node = dialog.current;
    const previous = document.activeElement;
    if (!node) return;
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    node.querySelector<HTMLButtonElement>("button:last-child")?.focus();
    return () => {
      if (typeof node.close === "function") node.close();
      else node.removeAttribute("open");
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, []);
  return (
    <dialog
      ref={dialog}
      className="scope-preview"
      aria-label="Skill 预览"
      aria-modal="true"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onClose();
      }}
    >
      {children}
    </dialog>
  );
}
