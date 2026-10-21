import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  Adapter,
  call,
  connect,
  connectionControl,
  ConnectionState,
  Connection,
  desktopAvailable,
  Entity,
  Kind,
  Status,
} from "./api";
import "./style.css";
import { useDiscardConfirmation } from "./useDiscardConfirmation";
import { Icon, IconName, useTheme, PageTitle, HelpTip } from "./ui";
import { ManagedWorkspace } from "./ManagedWorkspace";
import { SyncWorkspace } from "./SyncWorkspace";
import { SessionWorkspace } from "./SessionWorkspace";
import { McpWorkspace } from "./McpWorkspace";
import { ExecutionHosts } from "./ExecutionHosts";
import { CapabilityWorkspace } from "./CapabilityWorkspace";
import { TaskWorkspace } from "./TaskWorkspace";
import { CurrentIdentity } from "./IdentityWorkspace";
import { IdentityCenter } from "./IdentityCenter";
import { VirtualWorkspace } from "./VirtualWorkspace";
import { AgentSettings } from "./AgentSettings";

import {
  AppNavigation,
  MODULES,
  useNavigationPreferences,
  type NavigationPage,
  type OptionalModule,
} from "./Navigation";
const domains = MODULES;
type Page = NavigationPage;
type ConfigurationReport = {
  changed: boolean;
  results: {
    target_id: string;
    label: string;
    state: string;
    reload?: string;
    error?: { message: string; code: string };
  }[];
};

export function App() {
  const { confirm: confirmDiscard, confirmation } = useDiscardConfirmation();
  const { theme, toggleTheme } = useTheme();
  const { preferences, setPreferences } = useNavigationPreferences();
  const visibleDomains = domains.filter(
    (d) => !d.optional || preferences.optional[d.optional],
  );
  const visibleKind = (kind: Entity["kind"]) =>
    kind !== "device" &&
    (kind !== "task" || preferences.optional.task) &&
    (kind !== "session" || preferences.optional.session);
  const [hostGeneration, setHostGeneration] = useState(0);
  const [connection, setConnection] = useState<Connection | null>(null);
  const [hasUnsaved, setHasUnsaved] = useState(false);
  const [page, setPage] = useState<Page>("overview");
  const [status, setStatus] = useState<Status | null>(null);
  const [entities, setEntities] = useState<Entity[]>([]);
  const [adapters, setAdapters] = useState<Adapter[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const pageRef = useRef(page),
    refreshSequence = useRef(0);
  const [configurationReport, setConfigurationReport] =
    useState<ConfigurationReport | null>(null);
  const [configurationOpen, setConfigurationOpen] = useState(false);
  const configurationDialog = useRef<HTMLDialogElement>(null),
    eventCount = useRef<number | null>(null);
  useEffect(() => {
    eventCount.current = status?.event_count ?? null;
  }, [status?.event_count]);
  useEffect(() => {
    setConfigurationReport(null);
    setConfigurationOpen(false);
  }, [connection?.execution?.epoch]);
  useEffect(() => {
    const node = configurationDialog.current;
    if (configurationOpen && node && !node.open) {
      if (typeof node.showModal === "function") node.showModal();
      else node.setAttribute("open", "");
    }
  }, [configurationOpen]);
  pageRef.current = page;
  const [agentCapabilities, setAgentCapabilities] = useState<string[]>([]);
  const [agentIdentity, setAgentIdentity] = useState("current");
  const [activeIdentity, setActiveIdentity] = useState<CurrentIdentity | null>(
    null,
  );
  const [applicationRequest, setApplicationRequest] = useState<{
    sourceId: string;
    sequence: number;
  } | null>(null);
  function openApplication(id: string) {
    navigate("agents", id);
  }
  const [agent, setAgent] = useState("claude-code");
  const [cwd, setCwd] = useState("");
  const [prompt, setPrompt] = useState("");
  const [plan, setPlan] = useState<unknown>(null);
  const [apiMethod, setApiMethod] = useState("system.status");
  const [apiInput, setApiInput] = useState("{}");
  const [apiResult, setApiResult] = useState<unknown>(null);
  const selectedTool = connection?.tools?.find(
    (tool) => tool.name === `continuo_${apiMethod.replaceAll(".", "_")}`,
  );
  const domain = domains.find((d) => d.kind === page);

  async function navigate(next: Page, sourceId?: string) {
    if (busy) return false;
    if (next === page) return true;
    if (
      (next === "task" && !preferences.optional.task) ||
      (next === "session" && !preferences.optional.session)
    )
      return false;
    if (
      hasUnsaved &&
      !(await confirmDiscard("放弃尚未保存的工作记录并切换模块？"))
    )
      return false;
    setApplicationRequest((previous) =>
      next === "agents" && sourceId
        ? { sourceId, sequence: (previous?.sequence ?? 0) + 1 }
        : null,
    );
    setHasUnsaved(false);
    setPage(next);
    return true;
  }
  async function toggleOptional(kind: OptionalModule, enabled: boolean) {
    if (busy) return false;
    if (!enabled && page === kind && !(await navigate("overview")))
      return false;
    setPreferences((previous) => ({
      ...previous,
      optional: { ...previous.optional, [kind]: enabled },
    }));
    return true;
  }
  async function refresh() {
    if (pageRef.current !== page) return;
    const sequence = ++refreshSequence.current;
    const stillCurrent = () =>
      pageRef.current === page && refreshSequence.current === sequence;
    try {
      const nextConnection = await connect();
      const [nextStatus, nextEntities, nextAdapters, nextIdentity] =
        await Promise.all([
          call<Status>("system.status"),
          call<{ entities: Entity[] }>(
            "entity.list",
            domain ? { kind: domain.kind } : {},
          ),
          call<{ adapters: Adapter[] }>("agent.list"),
          call<CurrentIdentity>("identity.current"),
        ]);
      if (!stillCurrent()) return;
      setStatus(nextStatus);
      setEntities(nextEntities.entities.filter((e) => e.kind !== "device"));
      setAdapters(nextAdapters.adapters);
      setActiveIdentity(nextIdentity);
      setConnection(nextConnection);
    } catch (error) {
      if (!stillCurrent()) return;
      setConnection(null);
      setStatus(null);
      setEntities([]);
      setAdapters([]);
      throw error;
    }
  }
  const connected = connection !== null;
  const writable = connected && connection.permissions.writes;
  async function action(fn: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await fn();
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    setEntities([]);
    setPlan(null);
    setError("");
    void refresh().catch((e) => setError(String(e)));
  }, [page, hostGeneration]);

  useEffect(() => {
    if (
      !connection?.permissions.writes ||
      !connection.permissions.admin ||
      !connection.tools?.some(
        (t) => t.name === "continuo_configuration_reconcile",
      ) ||
      busy ||
      hasUnsaved
    )
      return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    async function scan() {
      try {
        if (document.visibilityState !== "hidden") {
          const report = await call<ConfigurationReport>(
            "configuration.reconcile",
          );
          if (stopped) return;
          const next = await call<Status>("system.status");
          if (stopped) return;
          setConfigurationReport(report);
          if (report.changed || eventCount.current !== next.event_count) {
            eventCount.current = next.event_count;
            await refresh();
          }
        }
      } catch (error) {
        if (!stopped) {
          setConfigurationReport({
            changed: false,
            results: [
              {
                target_id: "source-check",
                label: "自动检查",
                state: "blocked",
                error: { code: "source_check_failed", message: String(error) },
              },
            ],
          });
          try {
            const state = await connectionControl<ConnectionState>("status");
            if (!stopped)
              setConnection((previous) =>
                previous
                  ? { ...previous, execution: state.execution }
                  : previous,
              );
          } catch {
            if (!stopped)
              setConnection((previous) =>
                previous && previous.execution
                  ? {
                      ...previous,
                      execution: { ...previous.execution, connected: false },
                    }
                  : previous,
              );
          }
        }
      } finally {
        if (!stopped) timer = setTimeout(scan, 3500);
      }
    }
    timer = setTimeout(scan, 3500);
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [
    connection?.execution?.epoch,
    connection?.permissions.writes,
    connection?.permissions.admin,
    busy,
    hasUnsaved,
    page,
  ]);

  const agentContextKey =
    entities.map((e) => e.heads.map((h) => h.revision).join(",")).join(";") +
    ":" +
    activeIdentity?.selection.revision;
  useEffect(() => {
    setPlan(null);
  }, [agentContextKey]);

  useEffect(() => {
    if (page !== "agents" || agentIdentity !== "current") return;
    const preferred = activeIdentity?.context?.identity.data.preferred_agent;
    if (
      typeof preferred === "string" &&
      adapters.some((a) => a.id === preferred)
    )
      setAgent(preferred);
  }, [page, agentIdentity, activeIdentity?.selection.revision]);

  return (
    <div className={`shell navigation-mode-${preferences.mode}`}>
      {confirmation}
      <AppNavigation
        page={page}
        status={status}
        connected={connected}
        app={connection?.mode === "app"}
        busy={busy}
        preferences={preferences}
        onNavigate={navigate}
        onOptional={toggleOptional}
        onMode={(mode) => setPreferences((old) => ({ ...old, mode }))}
        onPosition={(position) =>
          setPreferences((old) => ({ ...old, position }))
        }
      />
      <main>
        <header className="topbar">
          <span>
            工作空间 <b>/</b>{" "}
            {domain?.label ??
              (
                {
                  overview: "概览",
                  workspace: "工作区",
                  preset: "预设",
                  agents: "Agent 配置",
                  sync: "跨设备同步",
                  runtime: "受管运行",
                  api: "接口控制台",
                } as Record<string, string>
              )[page]}
          </span>
          <div className="topbar-actions">
            <ExecutionHosts
              disabled={busy}
              signal={connection?.execution?.epoch}
              onBusy={setBusy}
              beforeSwitch={async () =>
                !hasUnsaved ||
                (await confirmDiscard(
                  "切换执行主机将放弃尚未保存的内容。继续？",
                ))
              }
              onChanged={async () => {
                ++refreshSequence.current;
                setConnection(null);
                setStatus(null);
                setEntities([]);
                setAdapters([]);
                setActiveIdentity(null);
                setApplicationRequest(null);
                setHasUnsaved(false);
                setPage("overview");
                setHostGeneration((n) => n + 1);
              }}
            />

            <span
              className={`connection-state ${connected ? "connected" : ""}`}
            >
              <span className="dot" />
              {connected && connection.execution?.connected === false
                ? "连接中断"
                : connected
                  ? connection.execution?.kind === "ssh"
                    ? "远程已连接"
                    : "本机已连接"
                  : "未连接"}
            </span>
            {connection?.mode === "web" && (
              <HelpTip label="连接权限">
                当前 Web 连接：
                {connection.permissions.writes ? "可写入" : "只读"} ·{" "}
                {connection.permissions.admin ? "可管理配置" : "管理未授权"} ·{" "}
                {connection.permissions.sync ? "同步已授权" : "同步未授权"}
                。权限由本机服务启动参数决定。
              </HelpTip>
            )}
            {!!configurationReport?.results.length && (
              <button
                className="configuration-status"
                onClick={() => setConfigurationOpen(true)}
              >
                {configurationReport.results.some((r) =>
                  ["blocked", "pending_apply", "external_changes"].includes(
                    r.state,
                  ),
                )
                  ? "配置待处理"
                  : "文件状态"}
              </button>
            )}
            <button
              className="icon-button"
              aria-label={theme === "light" ? "切换深色主题" : "切换浅色主题"}
              title={theme === "light" ? "深色主题" : "浅色主题"}
              onClick={toggleTheme}
            >
              <Icon name={theme === "light" ? "moon" : "sun"} size={16} />
            </button>
            <button
              className="icon-button"
              aria-label="刷新状态 ↻"
              title="刷新状态"
              disabled={busy}
              onClick={() => void action(refresh)}
            >
              <Icon name="refresh" size={16} />
            </button>
          </div>
        </header>
        {configurationOpen && (
          <dialog
            ref={configurationDialog}
            className="configuration-report"
            aria-label="配置更新状态"
            onCancel={(e) => {
              e.preventDefault();
              setConfigurationOpen(false);
            }}
          >
            <header>
              <h2>配置更新状态</h2>
              <button
                onClick={() => setConfigurationOpen(false)}
                aria-label="关闭配置更新状态"
              >
                <Icon name="close" />
              </button>
            </header>
            {configurationReport?.results.map((r) => (
              <div className="configuration-result" key={r.target_id}>
                <strong>{r.label}</strong>
                <span>
                  {(
                    {
                      updated: "文件已更新",
                      files_current: "文件为当前版本",
                      pending_apply: "等待手动应用",
                      external_changes: "有外部修改",
                      blocked: "更新受阻",
                    } as Record<string, string>
                  )[r.state] ?? r.state}
                </span>
                {r.error && <p role="status">{r.error.message}</p>}
                {r.reload && (
                  <small>
                    {r.reload === "on_next_resource_read"
                      ? "下次读取资料可见"
                      : "需新会话或重载后加载"}
                  </small>
                )}
              </div>
            ))}
            <HelpTip label="更新时机">
              App/Web
              运行时检查来源变更，接口编辑也按实例策略刷新。保留外部修改，不自动重启
              agent，当前会话加载状态未验证。
            </HelpTip>
          </dialog>
        )}
        <div className="content" key={hostGeneration}>
          {!desktopAvailable && !connected && (
            <div className="notice" role="status">
              <strong>连接本机 Continuo Web</strong>
              <p>
                在项目根目录构建 CLI，在 apps/desktop
                中构建页面并启动本机服务。然后打开终端显示的
                http://127.0.0.1:1421。
              </p>
              <pre>
                {
                  "cargo build -p continuo-cli\ncd apps/desktop\nnpm ci && npm run build\nnpm run web -- --allow-writes --allow-admin"
                }
              </pre>
              <p>
                普通浏览器通过本机服务读写数据；App 使用原生接口。直接打开 HTML
                文件或仅运行 Vite 不会连接数据。
              </p>
              <button onClick={() => void action(refresh)} disabled={busy}>
                重新连接 ↻
              </button>
            </div>
          )}
          {error && (
            <div className="error" role="alert">
              {error}
            </div>
          )}
          {page === "overview" && (
            <div className="overview">
              <div className="page-heading">
                <PageTitle
                  title="工作空间"
                  help="组合预设与身份，管理工作区、技能和工具连接。"
                />
                <span className="workspace-location">
                  <Icon name="device" size={15} />
                  {connection?.execution?.kind === "ssh"
                    ? connection.execution.label
                    : "当前设备"}{" "}
                  · {connection?.mode === "web" ? "Web" : "App"}
                </span>
              </div>
              <section className="overview-context">
                <div className="context-avatar">
                  <Icon name="identity" size={23} />
                </div>
                <div className="context-copy">
                  <small>当前身份</small>
                  <h2>
                    {activeIdentity?.context?.identity.name ??
                      (activeIdentity?.state === "unavailable"
                        ? "身份需要修复"
                        : "尚未选择身份")}
                  </h2>
                  <p>
                    {activeIdentity?.context?.identity.data.description
                      ? String(activeIdentity.context.identity.data.description)
                      : "为 agent 设置角色、提示词和按需资源。"}
                  </p>
                </div>
                <button
                  disabled={!connected}
                  onClick={() => navigate("identity")}
                >
                  管理身份
                  <Icon name="arrow" size={15} />
                </button>
              </section>
              <div className="overview-columns">
                <section className="overview-panel">
                  <div className="panel-title">
                    <h2>配置与资源</h2>
                    <small>5 个基础模块</small>
                  </div>
                  <div className="module-list">
                    {visibleDomains.map((d, index) => (
                      <React.Fragment key={d.kind}>
                        {d.optional && !visibleDomains[index - 1]?.optional && (
                          <p className="overview-addons-label">可选功能</p>
                        )}
                        <button
                          className="module-row"
                          onClick={() => navigate(d.kind)}
                        >
                          <span className={`module-icon module-${d.kind}`}>
                            <Icon name={d.kind as IconName} />
                          </span>
                          <span className="module-copy">
                            <strong>{d.label}</strong>
                            <small>{d.description}</small>
                          </span>
                          <span className="module-count">
                            {status?.counts[d.kind] ?? "—"}
                          </span>
                          <Icon name="chevron" size={14} />
                        </button>
                      </React.Fragment>
                    ))}
                  </div>
                </section>
                <section className="overview-panel">
                  <div className="panel-title">
                    <h2>最近更新</h2>
                    <small>
                      {status ? `${status.event_count} 条版本记录` : "等待连接"}
                    </small>
                  </div>
                  <div className="recent-list">
                    {entities
                      .filter(
                        (e) =>
                          visibleKind(e.kind) &&
                          !e.heads.every((h) => h.deleted),
                      )
                      .sort(
                        (a, b) =>
                          Math.max(...b.heads.map((h) => h.timestamp_ms)) -
                          Math.max(...a.heads.map((h) => h.timestamp_ms)),
                      )
                      .slice(0, 6)
                      .map((e) => (
                        <button
                          key={e.id}
                          className="recent-row"
                          onClick={() => {
                            if (e.kind === "device") return;
                            void navigate(
                              ["prompt", "reference"].includes(e.kind)
                                ? "identity"
                                : e.kind,
                            );
                          }}
                        >
                          <span className="recent-icon">
                            <Icon
                              name={
                                (domains.some((d) => d.kind === e.kind)
                                  ? e.kind
                                  : "file") as IconName
                              }
                              size={16}
                            />
                          </span>
                          <span>
                            <strong>{e.heads[0].name}</strong>
                            <small>
                              {e.conflicted
                                ? "存在并发版本"
                                : (domains.find((d) => d.kind === e.kind)
                                    ?.label ??
                                  (
                                    {
                                      prompt: "提示词",
                                      reference: "Reference",
                                      preset: "预设",
                                    } as Record<string, string>
                                  )[e.kind])}
                            </small>
                          </span>
                          <time>
                            {new Date(
                              Math.max(...e.heads.map((h) => h.timestamp_ms)),
                            ).toLocaleDateString(undefined, {
                              month: "short",
                              day: "numeric",
                            })}
                          </time>
                        </button>
                      ))}
                    {entities.filter(
                      (e) =>
                        visibleKind(e.kind) && !e.heads.every((h) => h.deleted),
                    ).length === 0 && (
                      <div className="overview-empty">
                        <span className="empty-icon">
                          <Icon name="file" size={25} />
                        </span>
                        <h3>工作空间已就绪</h3>
                        <p>创建第一条记录后，最近更新会显示在这里。</p>
                        <button
                          disabled={!connected}
                          onClick={() => navigate("identity")}
                        >
                          开始配置身份
                          <Icon name="arrow" size={14} />
                        </button>
                      </div>
                    )}
                  </div>
                </section>
              </div>
              <section className="overview-bottom">
                <div className="agent-summary">
                  <small>已接入</small>
                  {adapters.map((a) => (
                    <span key={a.id}>
                      <span className={`agent-monogram agent-${a.id}`}>
                        {a.id === "claude-code"
                          ? "C"
                          : a.id === "codex"
                            ? "O"
                            : "H"}
                      </span>
                      {a.name}
                    </span>
                  ))}
                  <button
                    className="text-button"
                    onClick={() => navigate("agents")}
                  >
                    查看适配
                    <Icon name="chevron" size={13} />
                  </button>
                </div>
                <button
                  className="sync-summary"
                  onClick={() => navigate("sync")}
                >
                  <Icon name="sync" />
                  <span>
                    <strong>
                      {status?.sync_configured
                        ? "已配置同步存储"
                        : "配置跨设备同步"}
                    </strong>
                    <small>
                      {status?.conflicts
                        ? `${status.conflicts} 个冲突待处理`
                        : "使用你自己的存储"}
                    </small>
                  </span>
                  <Icon name="chevron" size={14} />
                </button>
              </section>
            </div>
          )}
          {page === "workspace" && connected && (
            <VirtualWorkspace
              writable={writable}
              admin={!!connection?.permissions.admin}
              networkAllowed={!!connection?.permissions.sync}
              onBusyChange={setBusy}
              adapters={adapters}
              refreshSignal={status}
              onChange={refresh}
              onDirtyChange={setHasUnsaved}
            />
          )}
          {(page === "identity" || page === "preset") && connected && (
            <IdentityCenter
              onApply={openApplication}
              onConfigureAgents={() => void navigate("agents")}
              onConfigureWorkspace={() => void navigate("workspace")}
              onBusyChange={setBusy}
              key={page}
              mode={page === "preset" ? "preset" : "identity"}
              writable={writable}
              admin={!!connection?.permissions.admin}
              adapters={adapters}
              refreshSignal={status}
              onChange={refresh}
              onDirtyChange={setHasUnsaved}
            />
          )}
          {page === "task" && connected && (
            <TaskWorkspace
              writable={writable}
              adapters={adapters}
              refreshSignal={status}
              onChange={refresh}
              onDirtyChange={setHasUnsaved}
            />
          )}
          {page === "capability" && connected && (
            <CapabilityWorkspace
              onConfigureAgents={() => void navigate("agents")}
              onOpenWorkspaces={() => void navigate("workspace")}
              admin={!!connection?.permissions.admin}
              networkAllowed={!!connection?.permissions.sync}
              onBusyChange={setBusy}
              writable={writable}
              adapters={adapters}
              refreshSignal={status}
              onChange={refresh}
              onDirtyChange={setHasUnsaved}
            />
          )}
          {page === "mcp" && connected && (
            <McpWorkspace
              writable={writable}
              admin={!!connection?.permissions.admin}
              probes={!!connection?.permissions.probes}
              onBusyChange={setBusy}
              onConfigureAgents={() => void navigate("agents")}
              adapters={adapters}
              refreshSignal={status}
              onChange={refresh}
              onDirtyChange={setHasUnsaved}
            />
          )}
          {page === "session" && connected && (
            <>
              <div className="page-heading">
                <PageTitle
                  title="会话"
                  help="关联原生会话、身份和任务，准备恢复与接续材料。"
                />
              </div>
              <SessionWorkspace
                writable={writable}
                admin={connection.permissions.admin}
                adapters={adapters}
                refreshSignal={status}
                onChange={refresh}
                onDirtyChange={setHasUnsaved}
              />
            </>
          )}
          {page === "agents" && connected && (
            <AgentSettings
              writable={writable}
              admin={!!connection?.permissions.admin}
              adapters={adapters}
              refreshSignal={status}
              applicationRequest={applicationRequest}
              onDirtyChange={setHasUnsaved}
            >
              <details>
                <summary>开发接口：查看启动参数（高级）</summary>
                <form
                  className="settings-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void action(async () =>
                      setPlan(
                        await call("agent.prepare", {
                          agent,
                          cwd,
                          capability_ids: agentCapabilities,
                          ...(prompt ? { prompt } : {}),
                          ...(agentIdentity === "none"
                            ? { use_current_identity: false }
                            : agentIdentity !== "current"
                              ? { identity_id: agentIdentity }
                              : {}),
                        }),
                      ),
                    );
                  }}
                >
                  <h2>查看启动参数</h2>
                  <label>
                    Agent
                    <select
                      disabled={busy || !connected}
                      value={agent}
                      onChange={(e) => {
                        setAgent(e.target.value);
                        setPlan(null);
                      }}
                    >
                      <option value="claude-code">Claude Code</option>
                      <option value="codex">Codex</option>
                      <option value="hermes">Hermes</option>
                    </select>
                  </label>
                  <label>
                    工作身份
                    <select
                      disabled={busy || !connected}
                      value={agentIdentity}
                      onChange={(e) => {
                        setAgentIdentity(e.target.value);
                        setPlan(null);
                        const profile =
                          e.target.value === "current"
                            ? activeIdentity?.context?.identity.data
                            : entities.find(
                                (item) => item.id === e.target.value,
                              )?.heads[0].data;
                        if (
                          typeof profile?.preferred_agent === "string" &&
                          adapters.some((a) => a.id === profile.preferred_agent)
                        )
                          setAgent(profile.preferred_agent);
                      }}
                    >
                      <option value="current">
                        使用本机当前身份 ·{" "}
                        {activeIdentity?.context?.identity.name ??
                          (activeIdentity?.state === "unavailable"
                            ? "不可用"
                            : "未选择")}
                      </option>
                      <option value="none">本次不使用身份</option>
                      {entities
                        .filter(
                          (e) =>
                            e.kind === "identity" &&
                            !e.conflicted &&
                            !e.heads[0].deleted,
                        )
                        .map((e) => (
                          <option key={e.id} value={e.id}>
                            {e.heads[0].name}
                          </option>
                        ))}
                    </select>
                  </label>
                  <fieldset
                    className="binding-field"
                    disabled={busy || !connected}
                  >
                    <legend>本次额外能力</legend>
                    <p className="help">
                      身份绑定的能力自动加入；这里可以追加选择。生成时会检查正文、依赖与适用性。
                    </p>
                    {entities
                      .filter(
                        (e) =>
                          e.kind === "capability" &&
                          !e.conflicted &&
                          !e.heads[0].deleted,
                      )
                      .map((e) => (
                        <label className="binding-choice" key={e.id}>
                          <input
                            type="checkbox"
                            checked={agentCapabilities.includes(e.id)}
                            onChange={() => {
                              setAgentCapabilities((ids) =>
                                ids.includes(e.id)
                                  ? ids.filter((id) => id !== e.id)
                                  : [...ids, e.id],
                              );
                              setPlan(null);
                            }}
                          />
                          <span>{e.heads[0].name}</span>
                        </label>
                      ))}
                    {agentCapabilities
                      .filter(
                        (id) =>
                          !entities.some(
                            (e) =>
                              e.id === id &&
                              e.kind === "capability" &&
                              !e.conflicted &&
                              !e.heads[0].deleted,
                          ),
                      )
                      .map((id) => (
                        <label className="binding-choice" key={id}>
                          <input
                            type="checkbox"
                            checked
                            onChange={() => {
                              setAgentCapabilities((ids) =>
                                ids.filter((value) => value !== id),
                              );
                              setPlan(null);
                            }}
                          />
                          <span>
                            失效或冲突的额外能力
                            <small>{id} · 取消选择或在能力模块修复</small>
                          </span>
                        </label>
                      ))}
                  </fieldset>
                  <label>
                    本机工作目录
                    <input
                      required
                      placeholder="绝对路径"
                      disabled={busy || !connected}
                      value={cwd}
                      onChange={(e) => {
                        setCwd(e.target.value);
                        setPlan(null);
                      }}
                    />
                  </label>
                  <label>
                    开始时的工作指令
                    <textarea
                      disabled={busy || !connected}
                      value={prompt}
                      onChange={(e) => {
                        setPrompt(e.target.value);
                        setPlan(null);
                      }}
                      rows={3}
                    />
                  </label>
                  <button className="primary" disabled={busy || !connected}>
                    查看参数
                  </button>
                  <p className="help">
                    当前只生成计划，不启动进程或改写原生配置。
                  </p>
                  {plan != null && <pre>{JSON.stringify(plan, null, 2)}</pre>}
                </form>
              </details>
            </AgentSettings>
          )}
          {page === "api" && (
            <>
              <div className="page-heading">
                <PageTitle
                  title="接口控制台"
                  help="这里列出当前入口获授权的操作，与 agent 的 MCP 工具共享业务核心。输入真实参数，结果保存在当前设备。"
                />
              </div>
              <form
                className="settings-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  void action(async () => {
                    const params: unknown = JSON.parse(apiInput);
                    if (
                      !params ||
                      typeof params !== "object" ||
                      Array.isArray(params)
                    )
                      throw new Error("参数必须是 JSON 对象。");
                    setApiResult(
                      await call(apiMethod, params as Record<string, unknown>),
                    );
                  });
                }}
              >
                <h2>调用接口</h2>
                <label>
                  操作
                  <select
                    disabled={busy || !connected}
                    value={apiMethod}
                    onChange={(e) => {
                      setApiMethod(e.target.value);
                      setApiInput("{}");
                      setApiResult(null);
                    }}
                  >
                    {connection?.tools?.map((tool) => {
                      const method = tool.name.replace(
                        /^continuo_([a-z]+)_/,
                        "$1.",
                      );
                      return (
                        <option key={tool.name} value={method}>
                          {method}
                        </option>
                      );
                    })}
                  </select>
                </label>
                <p className="help">{selectedTool?.description}</p>
                <label>
                  JSON 参数
                  <textarea
                    rows={8}
                    disabled={busy || !connected}
                    value={apiInput}
                    onChange={(e) => setApiInput(e.target.value)}
                    spellCheck={false}
                  />
                </label>
                <button
                  className="primary"
                  disabled={busy || !connected || !selectedTool}
                >
                  调用 {apiMethod}
                </button>
                {selectedTool && (
                  <details>
                    <summary>查看参数格式</summary>
                    <pre>
                      {JSON.stringify(selectedTool.inputSchema, null, 2)}
                    </pre>
                  </details>
                )}
                {apiResult !== null && (
                  <pre aria-label="接口结果">
                    {JSON.stringify(apiResult, null, 2)}
                  </pre>
                )}
              </form>
            </>
          )}
          {page === "runtime" && connected && (
            <>
              <div className="page-heading">
                <PageTitle
                  title="受管运行"
                  help="检查受管配置，验证内置模拟程序的生命周期。"
                />
              </div>
              <ManagedWorkspace
                adapters={adapters}
                writable={writable}
                admin={!!connection?.permissions.admin}
                executionAllowed={!!connection?.permissions.processes}
                refreshSignal={status}
                onChange={refresh}
                onDirtyChange={setHasUnsaved}
              />
            </>
          )}
          {page === "sync" && connected && (
            <SyncWorkspace
              writable={writable}
              admin={!!connection?.permissions.admin}
              networkAllowed={!!connection?.permissions.sync}
              refreshSignal={status}
              onChange={refresh}
              onOpenModule={navigate}
              onDirtyChange={setHasUnsaved}
            />
          )}
        </div>
        <footer>
          <span>
            <span className="dot" /> 数据保存在
            {connection?.execution?.kind === "ssh"
              ? connection.execution.label
              : "当前设备"}
          </span>
          <span>App · Web · CLI · MCP</span>
        </footer>
      </main>
    </div>
  );
}
const root = document.getElementById("root");
if (root)
  createRoot(root).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
