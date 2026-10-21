import { useEffect, useRef, useState } from "react";
import { call, type Adapter } from "./api";
import { AgentLogo, AgentPicker } from "./AgentBrand";
import { Icon, Tabs, PageActions, HelpTip } from "./ui";
export type McpInstallationSelection = {
  agent: string;
  targetId: string;
  kind?: string;
  workspaceId?: string;
  workspaceAgent?: string;
};
type Scope = {
  id: string;
  kind: string;
  name: string;
  agent: string;
  profile?: string;
  target_id?: string;
  workspace_id?: string;
  supported: boolean;
  available?: boolean;
};
type Target = { id: string; agent: string; label: string; profile: string };
type Row = {
  key: string;
  id?: string;
  name: string;
  transport: string;
  installed: boolean;
  native_enabled?: boolean;
  managed: boolean;
  bound?: boolean;
  modified: boolean;
  update_available?: boolean;
  collision?: boolean;
  ready?: boolean;
  issues?: { code: string }[];
  adaptation_error?: { message: string };
  preview: unknown;
};
type View = {
  target?: Target;
  scope?: Scope;
  path: string | null;
  relative_path?: string;
  directory?: string;
  new_workspace_directory?: string;
  guidance?: string;
  source_changed?: boolean;
  files_intact?: boolean;
  revision: string;
  snapshot: string;
  entries: Row[];
  installed_count: number;
  managed_count: number;
};
type ImportPlan = {
  profile: unknown;
  native_preview: unknown;
  runtime_summary?: {
    executable: string;
    argument_count: number;
    parameters_hidden: boolean;
  };
  plan_digest: string;
};
type Plan = {
  id: string;
  enabled: boolean;
  key: string;
  path: string;
  entry: unknown;
  plan_digest: string;
  new_workspace_directory?: string;
  guidance?: string;
  changed_fields?: { field: string; change: string }[];
};
type Props = {
  adapters: Adapter[];
  writable: boolean;
  admin: boolean;
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onBusyChange?: (busy: boolean) => void;
  onConfigureAgents?: () => void;
  onManage: (id: string) => void;
  initialSelection?: McpInstallationSelection;
  onSelectionChange?: (selection: McpInstallationSelection) => void;
};
export function McpInstallations({
  adapters,
  writable,
  admin,
  refreshSignal,
  onChange,
  onBusyChange,
  onConfigureAgents,
  onManage,
  initialSelection,
  onSelectionChange,
}: Props) {
  const [scopes, setScopes] = useState<Scope[]>([]),
    [kind, setKind] = useState(initialSelection?.kind ?? "target"),
    [workspaceId, setWorkspaceId] = useState(
      initialSelection?.workspaceId ?? "",
    ),
    [workspaceAgent, setWorkspaceAgent] = useState(
      initialSelection?.workspaceAgent ?? adapters[0]?.id ?? "",
    ),
    [agent, setAgent] = useState(
      initialSelection?.agent ?? adapters[0]?.id ?? "",
    ),
    [targetId, setTargetId] = useState(initialSelection?.targetId ?? ""),
    [loaded, setView] = useState<View | null>(null),
    [query, setQuery] = useState(""),
    [filter, setFilter] = useState("all"),
    [busy, setBusy] = useState(false),
    [loading, setLoading] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState(""),
    [selected, setSelected] = useState<Row | null>(null),
    [plan, setPlan] = useState<Plan | null>(null),
    [importPlan, setImport] = useState<ImportPlan | null>(null);
  const dialog = useRef<HTMLDialogElement>(null),
    request = useRef(0);
  const targets = scopes
    .filter((s) => s.kind === "target")
    .map((s) => ({
      target: {
        id: s.target_id!,
        agent: s.agent,
        label: s.name,
        profile: s.profile ?? "default",
      },
      available: s.available,
    }));
  const workspaces = [
    ...new Map(
      scopes
        .filter((s) => s.kind === "workspace")
        .map((s) => [s.workspace_id!, { id: s.workspace_id!, name: s.name }]),
    ).values(),
  ];
  const visible = targets.filter((t) => t.target.agent === agent);
  const target =
    visible.find((t) => t.target.id === targetId)?.target ?? visible[0]?.target;
  const currentId = target?.id ?? "";
  const chosenWorkspace =
    workspaces.find((w) => w.id === workspaceId) ?? workspaces[0];
  const scopeId =
    kind === "target"
      ? currentId
        ? `target:${currentId}`
        : ""
      : chosenWorkspace
        ? `workspace:${chosenWorkspace.id}:${workspaceAgent}`
        : "";
  const scope = scopes.find((s) => s.id === scopeId);
  const view =
    loaded?.scope?.id === scopeId ||
    (kind === "target" && loaded?.target?.id === currentId)
      ? loaded
      : null;
  const currentAgent = kind === "target" ? agent : workspaceAgent;
  useEffect(() => {
    onSelectionChange?.({
      agent,
      targetId: currentId,
      kind,
      workspaceId: chosenWorkspace?.id ?? "",
      workspaceAgent,
    });
  }, [
    agent,
    currentId,
    kind,
    chosenWorkspace?.id,
    workspaceAgent,
    onSelectionChange,
  ]);
  useEffect(() => {
    let stopped = false;
    void call<{ scopes: Scope[] }>("mcp.scopes")
      .then((v) => {
        if (stopped) return;
        setScopes(v.scopes);
        setAgent((a) =>
          v.scopes.some((t) => t.kind === "target" && t.agent === a)
            ? a
            : (v.scopes.find((s) => s.kind === "target")?.agent ?? a),
        );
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
    setError("");
    setNotice("");
    setSelected(null);
    setPlan(null);
    setImport(null);
    if (!scopeId) {
      setView(null);
      return;
    }
    setLoading(true);
    void call<View>("mcp.scope_inspect", { scope_id: scopeId })
      .then((v) => {
        if (!stopped) setView(v);
      })
      .catch((e) => {
        if (!stopped) {
          setView(null);
          setError(String(e));
        }
      })
      .finally(() => {
        if (!stopped) setLoading(false);
      });
    return () => {
      stopped = true;
      request.current++;
    };
  }, [scopeId, refreshSignal]);
  useEffect(() => {
    onBusyChange?.(busy);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);
  useEffect(() => {
    if (!selected || !dialog.current) return;
    const prior = document.activeElement,
      node = dialog.current;
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    return () => {
      if (typeof node.close === "function") node.close();
      if (prior instanceof HTMLElement && prior.isConnected) prior.focus();
    };
  }, [selected]);
  async function refresh() {
    if (!scopeId) return;
    setLoading(true);
    setError("");
    try {
      setView(await call<View>("mcp.scope_inspect", { scope_id: scopeId }));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }
  async function preview(
    row: Row,
    enabled = !row.installed || row.native_enabled === false,
  ) {
    if (!view || !row.id) return;
    setBusy(true);
    setError("");
    setSelected(row);
    setPlan(null);
    setImport(null);
    const epoch = ++request.current;
    try {
      const p = await call<Plan>("mcp.scope_preview", {
        scope_id: scopeId,
        id: row.id,
        enabled,
        snapshot: view.snapshot,
      });
      if (epoch === request.current) setPlan(p);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function apply() {
    if (!plan) return;
    setBusy(true);
    setError("");
    try {
      setView(
        await call<View>("mcp.scope_apply", {
          scope_id: scopeId,
          id: plan.id,
          enabled: plan.enabled,
          plan_digest: plan.plan_digest,
          confirm_apply: true,
        }),
      );
      setSelected(null);
      setPlan(null);
      setNotice(
        kind === "workspace"
          ? "工作区新版本已生成。请打开下方的新目录并新建会话；旧目录和旧会话会保留。"
          : "原生配置已更新。请在 agent 中重新加载 MCP；需要时新建会话或重启，当前会话未验证。",
      );
      await onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function importPreview(row: Row) {
    setSelected(row);
    setPlan(null);
    setImport(null);
    setError("");
    setBusy(true);
    try {
      setImport(
        await call<ImportPlan>("mcp.install_import_preview", {
          target_id: currentId,
          key: row.key,
        }),
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function importNative() {
    if (!selected || !importPlan) return;
    setBusy(true);
    setError("");
    try {
      setView(
        await call<View>("mcp.install_import", {
          target_id: currentId,
          key: selected.key,
          name: selected.name,
          plan_digest: importPlan.plan_digest,
          confirm_import: true,
        }),
      );
      setSelected(null);
      setImport(null);
      setNotice(
        "已加入仓库并纳入管理。原生配置保持原样，已有凭据只留在执行主机。",
      );
      await onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function forget(row: Row) {
    if (!view || !row.id) return;
    setBusy(true);
    setError("");
    try {
      setView(
        await call<View>("mcp.install_forget", {
          target_id: currentId,
          id: row.id,
          expected_revision: view.revision,
        }),
      );
      await onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  const rows = (view?.entries ?? []).filter(
    (r) =>
      (filter === "all" ||
        (filter === "installed" && r.installed) ||
        (filter === "managed" && r.bound)) &&
      `${r.name} ${r.key}`.toLowerCase().includes(query.toLowerCase()),
  );
  return (
    <>
      <PageActions>
        <HelpTip label="MCP 安装">
          读取实例或工作区的原生配置，查看已安装与 Continuo
          管理的连接。安装位置和启停选择保存在执行主机。
        </HelpTip>
        <button
          disabled={busy || loading || !scopeId}
          onClick={() => void refresh()}
        >
          <Icon name="refresh" />
          刷新配置
        </button>
      </PageActions>
      <div className="skill-scope-layout">
        <aside className="scope-sidebar">
          <Tabs
            value={kind}
            onChange={setKind}
            disabled={busy}
            label="MCP 安装位置"
            items={[
              { value: "target", label: "实例" },
              { value: "workspace", label: "工作区" },
            ]}
          />
          {kind === "target" ? (
            <>
              <label>Agent</label>
              <AgentPicker
                adapters={adapters}
                value={agent}
                onChange={(a) => {
                  setAgent(a);
                  setTargetId("");
                }}
                disabled={busy}
                label="MCP agent"
              />
              <h3>实例 / profile</h3>
              {visible.map((t) => (
                <button
                  key={t.target.id}
                  className={`scope-item ${t.target.id === currentId ? "selected" : ""}`}
                  disabled={busy}
                  onClick={() => setTargetId(t.target.id)}
                >
                  <AgentLogo agent={t.target.agent} />
                  <span>
                    <strong>{t.target.label}</strong>
                    <small>
                      {t.target.profile}
                      {!t.available ? " · 路径不可用" : ""}
                    </small>
                  </span>
                </button>
              ))}
              {!visible.length && <p className="help">暂无实例</p>}
              {onConfigureAgents && (
                <button disabled={busy} onClick={onConfigureAgents}>
                  配置 agent
                </button>
              )}
            </>
          ) : (
            <>
              <h3>虚拟工作区</h3>
              {workspaces.map((w) => (
                <button
                  key={w.id}
                  className={`scope-item ${w.id === chosenWorkspace?.id ? "selected" : ""}`}
                  disabled={busy}
                  onClick={() => setWorkspaceId(w.id)}
                >
                  <Icon name="workspace" />
                  <span>
                    <strong>{w.name}</strong>
                    <small>各 agent 分别管理</small>
                  </span>
                </button>
              ))}
              {!workspaces.length && <p className="help">暂无工作区</p>}
            </>
          )}
        </aside>
        <section className="scope-content">
          {error && (
            <p className="error" role="alert">
              {error}
              {error.includes("恢复中断") && (
                <button
                  disabled={busy || !writable || !admin}
                  onClick={() =>
                    void (async () => {
                      setBusy(true);
                      try {
                        await call("mcp.install_recover");
                        await refresh();
                      } catch (e) {
                        setError(String(e));
                      } finally {
                        setBusy(false);
                      }
                    })()
                  }
                >
                  恢复中断的安装
                </button>
              )}
            </p>
          )}
          {notice && (
            <p className="notice" role="status">
              {notice}
            </p>
          )}
          {scope ? (
            <>
              <div className="scope-summary">
                <div>
                  <h2>
                    <AgentLogo agent={currentAgent} />
                    {scope.name}
                  </h2>
                  <p className="help">
                    {kind === "workspace"
                      ? (view?.relative_path ??
                        "此 agent 使用 profile MCP 配置")
                      : (view?.path ?? "正在核对配置位置…")}
                  </p>
                </div>
                <div className="scope-counts">
                  <span>
                    已安装 <b>{view?.installed_count ?? "—"}</b>
                  </span>
                  <span>
                    Continuo 管理 <b>{view?.managed_count ?? "—"}</b>
                  </span>
                </div>
              </div>
              {kind === "workspace" && (
                <>
                  <label>使用此工作区的 Agent</label>
                  <AgentPicker
                    inline
                    adapters={adapters}
                    value={workspaceAgent}
                    onChange={setWorkspaceAgent}
                    disabled={busy}
                    label="工作区 MCP agent"
                  />
                  {scope.supported ? (
                    <HelpTip label="工作区 MCP">{view?.guidance}</HelpTip>
                  ) : (
                    <p className="notice">
                      {adapters.find((a) => a.id === currentAgent)?.name ??
                        "所选 agent"}{" "}
                      暂不支持工作区级 MCP 配置。请切到「实例」管理 profile
                      的连接；工作区会话仍可使用该 profile 的 MCP。
                    </p>
                  )}
                  {view?.directory && (
                    <div className="workspace-mcp-location">
                      <button
                        disabled={busy}
                        onClick={() =>
                          void navigator.clipboard
                            .writeText(view.directory!)
                            .then(() =>
                              setNotice(
                                "已复制工作区目录，请用此目录打开 project 并新建会话。",
                              ),
                            )
                            .catch((e) => setError(String(e)))
                        }
                      >
                        复制工作区目录
                      </button>
                      <details>
                        <summary>配置位置</summary>
                        <p className="help">
                          <code className="path-text">{view.path}</code>
                        </p>
                      </details>
                    </div>
                  )}
                  {view?.source_changed && (
                    <p className="notice">
                      工作区来源或本机映射已变化，请更新 MCP 或重新生成工作区。
                    </p>
                  )}
                  {view?.files_intact === false && (
                    <p className="notice">
                      生成目录有外部修改，已暂停修改安装。请先检查并在工作区页面明确重新生成。
                    </p>
                  )}
                </>
              )}
              <div className="scope-toolbar">
                <input
                  aria-label="搜索安装的 MCP"
                  placeholder="搜索名称或注册名称"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
                <select
                  aria-label="MCP 安装筛选"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                >
                  <option value="all">全部连接</option>
                  <option value="installed">已安装</option>
                  <option value="managed">Continuo 管理</option>
                </select>
              </div>
              {loading ? (
                <p className="help">正在读取原生配置…</p>
              ) : (
                <div className="mcp-install-table">
                  <div className="mcp-install-columns">
                    <span>MCP / 注册名称</span>
                    <span>安装状态</span>
                    <span>管理</span>
                    <span>操作</span>
                  </div>
                  {rows.map((row, index) => (
                    <div
                      className="mcp-install-row"
                      key={`${row.id ?? "native"}:${row.key}:${index}`}
                    >
                      <button
                        className="mcp-row-preview"
                        aria-label={`预览 ${row.name}`}
                        onClick={() => {
                          setSelected(row);
                          setPlan(null);
                          setImport(null);
                        }}
                      >
                        <strong>{row.name}</strong>
                        <small>
                          {row.transport} · {row.key}
                        </small>
                      </button>
                      <span
                        className={`pill ${row.installed ? "success" : ""}`}
                      >
                        {row.modified
                          ? "外部修改"
                          : row.collision
                            ? "名称被占用"
                            : row.installed
                              ? row.native_enabled === false
                                ? "已安装 · 原生停用"
                                : "已安装"
                              : "未启用"}
                      </span>
                      <span className="help">
                        {row.bound
                          ? "Continuo"
                          : row.managed
                            ? "仓库"
                            : "外部配置"}
                      </span>
                      <div className="mcp-row-actions">
                        {row.id && (
                          <button
                            className="subtle"
                            disabled={busy}
                            onClick={() => onManage(row.id!)}
                          >
                            配置
                          </button>
                        )}
                        {!row.id && kind === "target" && (
                          <button
                            disabled={
                              !writable || !admin || busy || row.modified
                            }
                            onClick={() => void importPreview(row)}
                          >
                            纳入管理
                          </button>
                        )}
                        {row.id && (
                          <button
                            disabled={
                              !writable ||
                              !admin ||
                              busy ||
                              scope.supported === false ||
                              row.modified ||
                              row.collision ||
                              (!row.installed && row.ready === false)
                            }
                            title={row.adaptation_error?.message}
                            onClick={() => void preview(row)}
                          >
                            {row.installed && row.native_enabled !== false
                              ? "禁用"
                              : "启用"}
                          </button>
                        )}
                        {row.id &&
                          row.installed &&
                          row.native_enabled !== false &&
                          row.update_available && (
                            <button
                              disabled={
                                !writable || !admin || busy || row.modified
                              }
                              onClick={() => void preview(row, true)}
                            >
                              更新
                            </button>
                          )}
                      </div>
                    </div>
                  ))}
                  {!rows.length && (
                    <div className="empty scope-placeholder">
                      <Icon name="mcp" size={30} />
                      <h3>还没有 MCP 连接</h3>
                      <p>在仓库保存连接定义，再为选定的安装位置启用。</p>
                    </div>
                  )}
                </div>
              )}
            </>
          ) : (
            <div className="empty scope-placeholder">
              <Icon name="agents" size={30} />
              <h3>
                {kind === "workspace"
                  ? "先创建一个虚拟工作区"
                  : "先配置一个 agent 实例"}
              </h3>
              <p>
                {kind === "workspace"
                  ? "工作区独立于 agent，无需先绑定实例。"
                  : "选择实际运行 agent 的执行主机，再绑定它的配置目录。"}
              </p>
            </div>
          )}
        </section>
      </div>
      {selected && (
        <dialog
          ref={dialog}
          className="skill-preview-dialog mcp-preview-dialog"
          aria-label={`MCP 预览：${selected.name}`}
          onCancel={(e) => {
            e.preventDefault();
            if (!busy) {
              request.current++;
              setSelected(null);
              setPlan(null);
            }
          }}
        >
          <div className="detail-title">
            <div>
              <h2>{selected.name}</h2>
              <p className="help">
                {selected.key} · {selected.transport}
              </p>
            </div>
            <button
              disabled={busy}
              onClick={() => {
                request.current++;
                setSelected(null);
                setPlan(null);
              }}
            >
              关闭预览
            </button>
          </div>
          {importPlan ? (
            <>
              <p className="notice">
                将此连接加入仓库，并明确纳入 Continuo
                管理。不会改动当前原生配置。
              </p>
              <h3>可同步的定义</h3>
              <pre>{JSON.stringify(importPlan.profile, null, 2)}</pre>
              {importPlan.runtime_summary?.executable && (
                <p className="help">
                  本机程序：<code>{importPlan.runtime_summary.executable}</code>{" "}
                  · {importPlan.runtime_summary.argument_count}{" "}
                  个原生参数保留在私有快照。
                </p>
              )}
              <p className="help">
                已有参数和认证保留在实例私有快照，不会带入通用映射或检查接口。跨设备只同步定义，新设备仍需设置本机环境与认证。
              </p>
              <button
                className="primary"
                disabled={busy}
                onClick={() => void importNative()}
              >
                确认纳入管理
              </button>
            </>
          ) : plan ? (
            <>
              <p className="notice">
                {plan.enabled ? "将安装到" : "将从原生配置移除"}{" "}
                <code>{plan.path}</code>
              </p>
              {plan.new_workspace_directory && (
                <p className="notice">
                  将生成新的工作区目录：
                  <code className="path-text">
                    {plan.new_workspace_directory}
                  </code>
                  。请用此目录打开 project 并新建会话，旧目录会保留。
                </p>
              )}
              {plan.guidance && <p className="help">{plan.guidance}</p>}
              <pre>{JSON.stringify(plan.entry, null, 2)}</pre>
              {plan.changed_fields?.length ? (
                <p className="help">
                  字段变化：
                  {plan.changed_fields
                    .map(
                      (c) =>
                        `${c.field}（${c.change === "removed" ? "移除" : c.change === "added" ? "新增" : "更新"}）`,
                    )
                    .join("、")}
                </p>
              ) : null}
              {plan.enabled &&
                plan.changed_fields?.some(
                  (c) =>
                    c.change === "removed" &&
                    [
                      "env",
                      "headers",
                      "http_headers",
                      "bearer_token_env_var",
                    ].includes(c.field),
                ) && (
                  <p className="notice">
                    原生认证字段将被替换。需要保留认证时，请先在仓库的本机映射中补齐变量引用。
                  </p>
                )}
              <p className="help">
                其他连接会保留。保存配置不会启动 agent，也不会自动授权工具。
              </p>
              <div className="actions">
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() => void apply()}
                >
                  {plan.enabled ? "确认启用" : "确认禁用"}
                </button>
              </div>
            </>
          ) : (
            <>
              <p className="help">
                原生值已隐藏；这里只展示字段结构。已有凭据不会写入可同步定义。
              </p>
              <pre>{JSON.stringify(selected.preview, null, 2)}</pre>
              {selected.issues?.length ? (
                <p className="notice">需要先配置本机运行环境，再启用此连接。</p>
              ) : null}
              {selected.adaptation_error && (
                <p className="notice">{selected.adaptation_error.message}</p>
              )}
              {selected.id &&
                selected.bound &&
                writable &&
                admin &&
                kind === "target" && (
                  <button
                    disabled={busy || !writable || !admin}
                    onClick={() => void forget(selected)}
                  >
                    解除管理，保留原生配置
                  </button>
                )}
              {selected.id && (
                <button
                  disabled={busy}
                  onClick={() => {
                    setSelected(null);
                    onManage(selected.id!);
                  }}
                >
                  到仓库配置
                </button>
              )}
            </>
          )}
          {busy && <p role="status">正在处理…</p>}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
        </dialog>
      )}
    </>
  );
}
