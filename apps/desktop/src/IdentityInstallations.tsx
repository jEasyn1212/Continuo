import { useEffect, useRef, useState } from "react";
import { call, type Adapter, type Entity } from "./api";
import { AgentLogo, AgentPicker } from "./AgentBrand";
import { Icon, Tabs, PageActions, HelpTip } from "./ui";

export type IdentitySelection = {
  kind?: string;
  agent?: string;
  targetId?: string;
  workspaceId?: string;
  workspaceAgent?: string;
  sourceId?: string;
};
type Scope = {
  id: string;
  kind: string;
  name: string;
  agent: string;
  profile?: string;
  target_id?: string;
  workspace_id?: string;
  available: boolean;
};
type NativeFile = {
  path: string;
  relative_path?: string;
  purpose: string;
  exists: boolean | null;
  content: string | null;
  managed_range?: unknown;
  managed_whole_file?: boolean;
  error?: { message: string };
};
type Change = {
  path: string;
  relative_path?: string;
  before_path?: string;
  purpose: string;
  before: string | null;
  after: string | null;
};
type View = {
  scope: Scope;
  files: NativeFile[];
  source_id: string | null;
  configured_source_id?: string | null;
  source?: { id: string; name: string; kind: string };
  revision: string;
  file_state: string;
  source_changed: boolean;
  directory?: string;
  can_rollback: boolean;
  current_session_verified: false;
};
type Plan = {
  scope_id?: string;
  source_id?: string;
  source_name?: string;
  plan_digest: string;
  expected_revision: string;
  changes: Change[];
  reload: string;
  action?: string;
  restores_previous_application?: boolean;
  directory?: string;
  skill_index?: unknown[];
  skill_count?: number;
  mcp_ids?: string[];
  links?: unknown[];
  files?: unknown[];
  ready?: boolean;
  include_mcp?: boolean;
  blockers?: { code: string; message: string }[];
  mcp_plan?: {
    steps?: {
      id: string;
      action: string;
      plan?: {
        key: string;
        path: string;
        changed_fields?: { field: string; change: string }[];
      };
    }[];
    ids?: string[];
    supported?: boolean;
  };
};
type Props = {
  adapters: Adapter[];
  writable: boolean;
  admin: boolean;
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onBusyChange?: (busy: boolean) => void;
  onConfigureAgents?: () => void;
  onConfigureWorkspace?: () => void;
  onLibrary: () => void;
  initialSelection?: IdentitySelection;
  onSelectionChange?: (selection: IdentitySelection) => void;
};
const nameOf = (path: string) => path.split("/").at(-1) ?? path;
const identityFile = (file: { purpose: string }) =>
  ["resident_instructions", "reference_on_demand"].includes(file.purpose);
const purposeOf = (file: { purpose: string }) =>
  file.purpose === "resident_instructions" ? "常驻指令" : "按需资料";

function CurrentContent({ file }: { file: NativeFile }) {
  if (file.error)
    return (
      <p className="error" role="alert">
        读取受阻：{file.error.message}
      </p>
    );
  if (!file.exists)
    return (
      <div className="identity-preview-empty">
        <Icon name="file" />
        <p>尚未创建这个文件</p>
      </div>
    );
  const body = file.content ?? "";
  const start = body.indexOf("<!-- continuo:identity:start -->"),
    end =
      body.indexOf("<!-- continuo:identity:end -->") +
      "<!-- continuo:identity:end -->".length;
  return (
    <pre className="identity-file-content" aria-label="当前文件内容">
      {file.managed_range && start >= 0 ? (
        <>
          {body.slice(0, start)}
          <mark title="Continuo 标记区块">{body.slice(start, end)}</mark>
          {body.slice(end)}
        </>
      ) : (
        body || "（空文件）"
      )}
    </pre>
  );
}
function FileDiff({ change }: { change: Change }) {
  const before = (change.before ?? "").split("\n"),
    after = (change.after ?? "").split("\n");
  let prefix = 0,
    suffix = 0;
  while (
    prefix < Math.min(before.length, after.length) &&
    before[prefix] === after[prefix]
  )
    prefix++;
  while (
    suffix < Math.min(before.length, after.length) - prefix &&
    before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
  )
    suffix++;
  const lines = [
    ...before.slice(0, prefix).map((text) => ({ kind: "same", text })),
    ...before
      .slice(prefix, before.length - suffix)
      .map((text) => ({ kind: "removed", text })),
    ...after
      .slice(prefix, after.length - suffix)
      .map((text) => ({ kind: "added", text })),
    ...after
      .slice(after.length - suffix)
      .map((text) => ({ kind: "same", text })),
  ];
  return (
    <pre className="identity-file-content identity-diff" aria-label="文件差异">
      {lines.map((line, index) => (
        <span key={index} className={`diff-${line.kind}`}>
          <i>
            {line.kind === "added" ? "+" : line.kind === "removed" ? "−" : " "}
          </i>
          {line.text || " "}
        </span>
      ))}
    </pre>
  );
}

export function IdentityInstallations(props: Props) {
  const [kind, setKind] = useState(props.initialSelection?.kind ?? "target"),
    [agent, setAgent] = useState(
      props.initialSelection?.agent ?? props.adapters[0]?.id ?? "",
    ),
    [workspaceAgent, setWorkspaceAgent] = useState(
      props.initialSelection?.workspaceAgent ?? props.adapters[0]?.id ?? "",
    ),
    [targetId, setTargetId] = useState(props.initialSelection?.targetId ?? ""),
    [workspaceId, setWorkspaceId] = useState(
      props.initialSelection?.workspaceId ?? "",
    ),
    [sourceId, setSourceId] = useState(props.initialSelection?.sourceId ?? ""),
    [scopes, setScopes] = useState<Scope[]>([]),
    [sources, setSources] = useState<Entity[]>([]),
    [view, setView] = useState<View | null>(null),
    [plan, setPlan] = useState<Plan | null>(null),
    [currentPath, setCurrentPath] = useState(""),
    [generatedPath, setGeneratedPath] = useState(""),
    [previewMode, setPreviewMode] = useState("file"),
    [busy, setBusy] = useState(false),
    [loading, setLoading] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState(""),
    [tick, setTick] = useState(0),
    [includeMcp, setIncludeMcp] = useState(true);
  const request = useRef(0);
  const targets = scopes.filter(
      (s) => s.kind === "target" && s.agent === agent,
    ),
    workspaces = [
      ...new Map(
        scopes
          .filter((s) => s.kind === "workspace")
          .map((s) => [s.workspace_id!, s]),
      ).values(),
    ],
    target = targets.find((s) => s.target_id === targetId) ?? targets[0],
    workspace =
      workspaces.find((s) => s.workspace_id === workspaceId) ?? workspaces[0],
    scopeId =
      kind === "target"
        ? (target?.id ?? "")
        : workspace
          ? `workspace:${workspace.workspace_id}:${workspaceAgent}`
          : "",
    current = view?.scope.id === scopeId ? view : null,
    currentFiles = [...(current?.files ?? [])].sort(
      (a, b) =>
        Number(b.purpose === "resident_instructions") -
        Number(a.purpose === "resident_instructions"),
    ),
    currentFile =
      currentFiles.find((f) => f.path === currentPath) ?? currentFiles[0],
    generatedFiles = (plan?.changes ?? [])
      .filter(identityFile)
      .sort(
        (a, b) =>
          Number(b.purpose === "resident_instructions") -
          Number(a.purpose === "resident_instructions"),
      ),
    generatedFile =
      generatedFiles.find((f) => f.path === generatedPath) ?? generatedFiles[0],
    configuredSource = sources.find(
      (s) => s.id === current?.configured_source_id,
    ),
    source = sources.find((s) => s.id === sourceId),
    canWrite = props.writable && props.admin;
  useEffect(() => {
    props.onBusyChange?.(busy);
    return () => props.onBusyChange?.(false);
  }, [busy, props.onBusyChange]);
  useEffect(() => {
    props.onSelectionChange?.({
      kind,
      agent,
      targetId: target?.target_id,
      workspaceId: workspace?.workspace_id,
      workspaceAgent,
      sourceId,
    });
  }, [
    kind,
    agent,
    target?.target_id,
    workspace?.workspace_id,
    workspaceAgent,
    sourceId,
    props.onSelectionChange,
  ]);
  useEffect(() => {
    let cancelled = false;
    if (!props.admin) return;
    void Promise.all([
      call<{ scopes: Scope[] }>("identity.scopes"),
      call<{ entities: Entity[] }>("entity.list"),
    ])
      .then(([locations, all]) => {
        if (cancelled) return;
        setScopes(locations.scopes);
        setSources(
          all.entities.filter(
            (e) =>
              ["identity", "preset"].includes(e.kind) &&
              !e.heads.every((h) => h.deleted),
          ),
        );
        setAgent((a) =>
          locations.scopes.some((s) => s.kind === "target" && s.agent === a)
            ? a
            : (locations.scopes.find((s) => s.kind === "target")?.agent ?? a),
        );
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [props.refreshSignal, props.admin, tick]);
  useEffect(() => {
    const serial = ++request.current;
    setView(null);
    setPlan(null);
    setCurrentPath("");
    setGeneratedPath("");
    setError("");
    if (!scopeId || !props.admin) {
      setLoading(false);
      return;
    }
    setLoading(true);
    void call<View>("identity.scope_inspect", { scope_id: scopeId })
      .then((v) => {
        if (serial !== request.current) return;
        setView(v);
        setSourceId((id) => id || v.source_id || "");
      })
      .catch((e) => {
        if (serial === request.current) setError(String(e));
      })
      .finally(() => {
        if (serial === request.current) setLoading(false);
      });
    return () => {
      request.current++;
    };
  }, [scopeId, props.refreshSignal, props.admin, tick]);
  function resetSelection() {
    setPlan(null);
    setNotice("");
    setError("");
  }
  async function preview(rollback = false) {
    const serial = ++request.current;
    setBusy(true);
    setError("");
    setPlan(null);
    setNotice("");
    try {
      const p = rollback
        ? await call<Plan>("configuration.rollback_preview", {
            target_id: target!.target_id,
          })
        : await call<Plan>("identity.bundle_preview", {
            include_mcp: includeMcp,
            scope_id: scopeId,
            ...(kind === "target" ? { id: sourceId } : {}),
          });
      if (serial === request.current) {
        setPlan(p);
        setGeneratedPath("");
        setPreviewMode(rollback ? "diff" : "file");
      }
    } catch (e) {
      if (serial === request.current) setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function apply() {
    if (!plan) return;
    setBusy(true);
    setError("");
    try {
      if (plan.action === "rollback")
        await call("configuration.rollback", {
          target_id: target!.target_id,
          expected_revision: plan.expected_revision,
        });
      else
        await call("identity.bundle_apply", {
          include_mcp: includeMcp,
          scope_id: scopeId,
          ...(kind === "target" ? { id: sourceId } : {}),
          plan_digest: plan.plan_digest,
          confirm_apply: true,
        });
      setPlan(null);
      setView(
        await call<View>("identity.scope_inspect", { scope_id: scopeId }),
      );
      setNotice(
        kind === "workspace"
          ? "工作区文件已生成。复制新目录在 agent 中打开，并开启新会话；旧目录仍然保留。"
          : plan.action === "rollback"
            ? "已撤回上次应用。当前会话是否重新加载尚未确认，请按 agent 要求新建会话或重载。"
            : plan.reload === "on_next_resource_read"
              ? "文件已更新。按需资料下次读取可见；当前会话加载状态尚未确认。"
              : "原生文件已更新。常驻指令需新会话或重载后加载，当前会话尚未确认。",
      );
      await props.onChange();
    } catch (e) {
      setError(String(e));
      setPlan(null);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <PageActions>
        <HelpTip label="身份安装">
          原生文件和生成文件分别预览，确认差异后应用。文件更新不代表正在运行的会话已经加载；实例路径统一在
          Agent 配置中管理。
        </HelpTip>
        <button
          disabled={busy || loading || !props.admin}
          onClick={() => {
            resetSelection();
            setTick((n) => n + 1);
          }}
        >
          <Icon name="refresh" />
          刷新配置
        </button>
      </PageActions>
      <div className="skill-scope-layout identity-install-layout">
        <aside className="scope-sidebar">
          <Tabs
            label="身份安装位置"
            value={kind}
            disabled={busy}
            onChange={(value) => {
              resetSelection();
              setKind(value);
            }}
            items={[
              { value: "target", label: "实例" },
              { value: "workspace", label: "工作区" },
            ]}
          />
          {kind === "target" ? (
            <>
              <label>Agent</label>
              <AgentPicker
                adapters={props.adapters}
                value={agent}
                label="身份 agent"
                disabled={busy}
                onChange={(a) => {
                  resetSelection();
                  setAgent(a);
                  setTargetId("");
                }}
              />
              <h3>实例 / profile</h3>
              {targets.map((t) => (
                <button
                  className={`scope-item ${t.id === scopeId ? "selected" : ""}`}
                  disabled={busy}
                  key={t.id}
                  onClick={() => {
                    resetSelection();
                    setTargetId(t.target_id!);
                  }}
                >
                  <AgentLogo agent={t.agent} />
                  <span>
                    <strong>{t.name}</strong>
                    <small>
                      {t.profile}
                      {!t.available && " · 路径不可用"}
                    </small>
                  </span>
                </button>
              ))}
              {!targets.length && <p className="help">暂无实例</p>}
              {props.onConfigureAgents && (
                <button disabled={busy} onClick={props.onConfigureAgents}>
                  配置 agent
                </button>
              )}
            </>
          ) : (
            <>
              <h3>虚拟工作区</h3>
              {workspaces.map((w) => (
                <button
                  key={w.workspace_id}
                  className={`scope-item ${w.workspace_id === workspace?.workspace_id ? "selected" : ""}`}
                  disabled={busy}
                  onClick={() => {
                    resetSelection();
                    setWorkspaceId(w.workspace_id!);
                  }}
                >
                  <Icon name="workspace" />
                  <span>
                    <strong>{w.name}</strong>
                    <small>共用工作区身份组合</small>
                  </span>
                </button>
              ))}
              {!workspaces.length && <p className="help">暂无工作区</p>}
            </>
          )}
        </aside>
        <section className="scope-content identity-install-content">
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          {notice && (
            <p className="notice" role="status">
              {notice}
            </p>
          )}
          {!props.admin ? (
            <div className="empty">
              <h3>需要原生配置访问权限</h3>
              <p>
                此连接未开放执行主机的文件读取，请在连接设置中开启管理权限。
              </p>
            </div>
          ) : loading ? (
            <p className="help" role="status">
              正在读取原生身份文件…
            </p>
          ) : !current ? (
            <div className="empty">
              <Icon name="file" size={24} />
              <h3>{scopeId ? "暂时无法读取此位置" : "选择安装位置"}</h3>
              <p>
                先配置 agent
                实例，或创建一个虚拟工作区。身份资料可以在仓库里独立管理。
              </p>
              <button onClick={props.onLibrary}>打开身份仓库</button>
            </div>
          ) : (
            <>
              <div className="scope-heading">
                <div>
                  <h2>{current.scope.name}</h2>
                  <p className="help">
                    {kind === "target"
                      ? `${current.scope.agent} · ${target?.profile}`
                      : "工作区身份、提示词与 References 共同生成"}
                  </p>
                </div>
                <span
                  className={`pill ${current.file_state === "modified" ? "warn" : current.source_id || current.directory ? "good" : ""}`}
                >
                  {current.file_state === "recovery_required"
                    ? "需要恢复写入"
                    : current.file_state === "modified"
                      ? "文件有外部修改"
                      : current.directory
                        ? "已生成"
                        : current.source_id
                          ? "已安装"
                          : currentFiles.some(
                                (f) =>
                                  f.purpose === "resident_instructions" &&
                                  f.exists,
                              )
                            ? "原生配置"
                            : "尚未安装身份"}
                </span>
              </div>
              {kind === "workspace" && (
                <AgentPicker
                  adapters={props.adapters}
                  value={workspaceAgent}
                  inline
                  label="工作区身份 agent"
                  disabled={busy}
                  onChange={(a) => {
                    resetSelection();
                    setWorkspaceAgent(a);
                  }}
                />
              )}
              <div className="identity-install-toolbar">
                {kind === "target" ? (
                  <label>
                    身份或预设
                    <select
                      value={sourceId}
                      disabled={busy}
                      onChange={(e) => {
                        resetSelection();
                        setSourceId(e.target.value);
                      }}
                    >
                      <option value="">选择要应用的组合</option>
                      {sources.map((s) => (
                        <option key={s.id} value={s.id} disabled={s.conflicted}>
                          {s.kind === "preset" ? "预设" : "身份"} ·{" "}
                          {s.heads[0].name}
                          {s.conflicted ? "（需合并）" : ""}
                        </option>
                      ))}
                    </select>
                  </label>
                ) : (
                  <div className="identity-workspace-source">
                    <span>工作区组合</span>
                    <strong>
                      {configuredSource?.heads[0].name ??
                        (current.configured_source_id
                          ? "关联来源已不可用"
                          : "仅工作区提示词")}
                    </strong>
                    {props.onConfigureWorkspace && (
                      <button
                        disabled={busy}
                        onClick={props.onConfigureWorkspace}
                      >
                        编辑工作区组合
                      </button>
                    )}
                  </div>
                )}
                <label className="binding-choice">
                  <input
                    type="checkbox"
                    checked={includeMcp}
                    disabled={busy}
                    onChange={(e) => {
                      resetSelection();
                      setIncludeMcp(e.target.checked);
                    }}
                  />
                  包含关联 MCP{" "}
                  <HelpTip label="完整应用">
                    一起预览提示词、按需资料、Skills 和
                    MCP；缺少映射时先补齐，手动停用的资源保留选择。取消勾选只应用身份与
                    Skills。
                  </HelpTip>
                </label>
                <button
                  className="primary"
                  disabled={
                    busy ||
                    (kind === "target" && (!source || source.conflicted))
                  }
                  onClick={() => void preview()}
                >
                  <Icon name="file" />
                  生成预览
                </button>
              </div>
              {current.source_changed && (
                <p className="help identity-update-hint">
                  组合资料已有变化，生成预览后可更新。
                </p>
              )}
              {plan && plan.action !== "rollback" && (
                <section
                  className="application-summary"
                  aria-label="完整应用检查"
                >
                  <div className="application-components">
                    <span>指令</span>
                    <span>References · 按需读取</span>
                    <span>
                      Skills ·{" "}
                      {plan.skill_index?.length ?? plan.skill_count ?? 0}
                    </span>
                    <span>
                      MCP ·{" "}
                      {includeMcp ? (plan.mcp_ids?.length ?? 0) : "本次不应用"}
                    </span>
                  </div>
                  {plan.mcp_plan?.steps?.map((step) => (
                    <div className="application-mcp-step" key={step.id}>
                      <span>
                        <code>{step.plan?.key ?? step.id}</code>
                        {step.plan?.path && (
                          <HelpTip label="MCP 配置变更">
                            <code>{step.plan.path}</code>
                            {step.plan.changed_fields?.map((f) => (
                              <div key={f.field}>
                                {f.field} ·{" "}
                                {(
                                  {
                                    added: "新增",
                                    removed: "移除",
                                    changed: "更新",
                                  } as Record<string, string>
                                )[f.change] ?? f.change}
                              </div>
                            ))}
                          </HelpTip>
                        )}
                      </span>
                      <span>
                        {(
                          {
                            kept_disabled: "保留停用",
                            unchanged: "保持不变",
                            enable_or_update: "启用 / 更新",
                            disable: "停用",
                          } as Record<string, string>
                        )[step.action] ?? step.action}
                      </span>
                    </div>
                  ))}
                  {plan.blockers?.map((b, i) => (
                    <p className="notice error" role="alert" key={i}>
                      {(
                        {
                          mcp_not_ready:
                            "MCP 缺少运行配置，请先在 MCP 仓库补齐映射。",
                          workspace_mcp_unsupported:
                            "此 agent 不支持工作区 MCP。可改用实例配置，或取消包含关联 MCP。",
                          mcp_name_conflict:
                            "MCP 注册名称与已有配置冲突，请先处理。",
                          mcp_native_modified:
                            "MCP 有外部修改，请先核对原生配置。",
                        } as Record<string, string>
                      )[b.code] ?? b.message}
                    </p>
                  ))}
                </section>
              )}
              <div className="identity-preview-grid">
                <article
                  className="identity-preview-pane"
                  aria-label="当前配置预览"
                >
                  <header>
                    <div>
                      <h3>
                        当前配置{" "}
                        <HelpTip label="当前配置">
                          直接读取选定位置的原生文件。文件已更新不代表运行中的会话已重新加载。
                        </HelpTip>
                      </h3>
                      <p>
                        {current.source
                          ? `上次应用：${current.source.name}`
                          : kind === "workspace"
                            ? "当前生成目录中的文件"
                            : "直接读取 agent 的原生文件"}
                      </p>
                    </div>
                    <span className="pill">原生文件</span>
                  </header>
                  {currentFiles.length ? (
                    <>
                      <label className="identity-file-picker">
                        文件
                        <select
                          aria-label="当前配置文件"
                          value={currentFile?.path ?? ""}
                          disabled={busy}
                          onChange={(e) => setCurrentPath(e.target.value)}
                        >
                          {currentFiles.map((f) => (
                            <option key={f.path} value={f.path}>
                              {nameOf(f.path)} · {purposeOf(f)}
                            </option>
                          ))}
                        </select>
                      </label>
                      <div className="identity-file-path">
                        <details>
                          <summary>
                            <code title={currentFile.path}>
                              {currentFile.path}
                            </code>
                          </summary>
                          <code>{currentFile.path}</code>
                        </details>
                      </div>
                      <CurrentContent file={currentFile} />
                      <footer>
                        {currentFile.purpose === "reference_on_demand"
                          ? "资料正文仅按需读取，不进入常驻提示词。"
                          : currentFile.managed_range
                            ? "着色部分为 Continuo 标记区块；其余为原有内容。"
                            : currentFile.managed_whole_file
                              ? "工作区生成文件；不代表运行中的会话已加载。"
                              : "完整原生文件；尚无可确认的 Continuo 身份区块。"}
                      </footer>
                    </>
                  ) : (
                    <div className="identity-preview-empty">
                      <Icon name="file" />
                      <p>还没有生成此 agent 的工作区文件</p>
                    </div>
                  )}
                </article>
                <article
                  className="identity-preview-pane"
                  aria-label="生成文件预览"
                >
                  <header>
                    <div>
                      <h3>
                        {plan?.action === "rollback" ? "撤回预览" : "生成预览"}{" "}
                        <HelpTip label="生成文件">
                          按当前组合生成完整文件和 References
                          链接；请核对差异后应用。撤回会恢复上次应用前的文件。
                        </HelpTip>
                      </h3>
                      <p>
                        {plan
                          ? plan.action === "rollback"
                            ? "恢复到上次应用之前的文件"
                            : kind === "target"
                              ? (plan.source_name ?? "身份组合")
                              : "根据当前工作区组合生成"
                          : "选择组合后生成完整文件"}
                      </p>
                    </div>
                    {plan && (
                      <Tabs
                        label="生成预览方式"
                        value={previewMode}
                        disabled={busy}
                        onChange={setPreviewMode}
                        items={[
                          { value: "file", label: "文件" },
                          { value: "diff", label: "差异" },
                        ]}
                      />
                    )}
                  </header>
                  {plan && generatedFile ? (
                    <>
                      <label className="identity-file-picker">
                        文件
                        <select
                          aria-label="生成配置文件"
                          value={generatedFile.path}
                          disabled={busy}
                          onChange={(e) => setGeneratedPath(e.target.value)}
                        >
                          {generatedFiles.map((f) => (
                            <option key={f.path} value={f.path}>
                              {nameOf(f.path)} · {purposeOf(f)}
                              {f.after === null ? " · 撤回" : ""}
                            </option>
                          ))}
                        </select>
                      </label>
                      <div className="identity-file-path">
                        <details>
                          <summary>
                            <code title={generatedFile.path}>
                              {generatedFile.path}
                            </code>
                          </summary>
                          <code>{generatedFile.path}</code>
                        </details>
                      </div>
                      {previewMode === "diff" ? (
                        <FileDiff change={generatedFile} />
                      ) : generatedFile.after === null ? (
                        <div className="identity-preview-empty">
                          <p>
                            {kind === "workspace"
                              ? "新目录不包含此文件；旧目录保留原文件。"
                              : "此文件将被移除"}
                          </p>
                        </div>
                      ) : (
                        <pre
                          className="identity-file-content"
                          aria-label="生成文件内容"
                        >
                          {generatedFile.after || "（空文件）"}
                        </pre>
                      )}
                      <footer>
                        {generatedFile.before === generatedFile.after
                          ? "此文件内容没有变化。"
                          : generatedFile.purpose === "reference_on_demand"
                            ? "保存为独立 Markdown，AI 需要时再读取。"
                            : "完整应用结果，包含保留的原生内容。"}
                      </footer>
                    </>
                  ) : (
                    <div className="identity-preview-empty">
                      <Icon name="file" />
                      <h4>应用之前，先看结果</h4>
                      <p>常驻指令、References 和文件差异会在这里展示。</p>
                    </div>
                  )}
                </article>
              </div>
              <div className="identity-install-footer">
                <HelpTip label="文件与会话">
                  文件配置可核对；当前会话加载未验证。常驻指令变化需新会话或重载，Continuo
                  不自动重启 agent。
                </HelpTip>
                <div className="actions">
                  {kind === "target" &&
                    current.source_id &&
                    current.can_rollback && (
                      <button
                        disabled={
                          !canWrite || busy || current.file_state !== "applied"
                        }
                        onClick={() => void preview(true)}
                      >
                        预览撤回上次应用
                      </button>
                    )}
                  {plan && (
                    <button disabled={busy} onClick={() => setPlan(null)}>
                      取消预览
                    </button>
                  )}
                  {plan && (
                    <button
                      className={
                        plan.action === "rollback" ? "danger" : "primary"
                      }
                      disabled={!canWrite || busy || plan.ready === false}
                      onClick={() => void apply()}
                    >
                      {busy
                        ? "正在应用…"
                        : plan.action === "rollback"
                          ? "确认撤回上次应用"
                          : kind === "workspace"
                            ? "应用到新工作区目录"
                            : "应用上述文件修改"}
                    </button>
                  )}
                </div>
              </div>
              {plan && (
                <details className="identity-application-details">
                  <summary>应用范围与关联资源</summary>
                  <p>
                    References 正文单独保存；
                    {plan.skill_index?.length ?? plan.skill_count ?? 0} 个 Skill
                    按需使用。身份中的 MCP 关联不会自动安装，连接在 MCP
                    安装页管理。
                  </p>
                  {kind === "target" ? (
                    <ul>
                      {plan.changes.map((c) => (
                        <li key={c.path}>
                          <code>{c.path}</code>
                          <span>
                            {c.before === c.after
                              ? "无变化"
                              : c.after === null
                                ? "移除"
                                : c.before === null
                                  ? "新增"
                                  : "更新"}
                          </span>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <p>
                      工作区会同时生成已配置的项目链接、Skills 和 MCP
                      文件，保留旧目录。
                    </p>
                  )}
                </details>
              )}
              {kind === "workspace" &&
                (current.directory || plan?.directory) && (
                  <div className="identity-workspace-directory">
                    <button
                      onClick={() =>
                        void navigator.clipboard
                          .writeText(plan?.directory ?? current.directory!)
                          .then(() => setNotice("工作区目录已复制。"))
                          .catch((e) => setError(String(e)))
                      }
                    >
                      复制{plan?.directory ? "新" : "当前"}工作区目录
                    </button>
                    <details>
                      <summary>查看完整目录</summary>
                      <code>{plan?.directory ?? current.directory}</code>
                    </details>
                  </div>
                )}
            </>
          )}
        </section>
      </div>
    </>
  );
}
