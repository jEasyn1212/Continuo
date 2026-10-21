import { DirectoryPicker } from "./DirectoryPicker";
import { ReactNode, useEffect, useState } from "react";
import { Adapter, call, Entity } from "./api";
import { Tabs, PageTitle, HelpTip, ModulePage, PageActions } from "./ui";
import { AgentLogo } from "./AgentBrand";
import { useUnsavedChanges } from "./useUnsavedChanges";
interface Layout {
  profile_home: string;
  instruction_path: string;
  skills_path: string;
  references_path: string;
  instruction_scope?: string;
}
interface Target {
  id: string;
  revision: string;
  agent: string;
  profile: string;
  config_root: string;
  label: string;
  auto_update: boolean;
}
interface TargetView {
  target: Target;
  layout?: Layout;
  available: boolean;
  application?: {
    source_id: string;
    source_revision: string;
    revision: string;
  } | null;
  error?: { message: string };
}
interface Discovery {
  config_root: string;
  profiles: { profile: string; layout: Layout }[];
}
interface Preview {
  source_id: string;
  target: Target;
  plan_digest: string;
  resident_instructions: string;
  reference_index: unknown[];
  skill_index: unknown[];
  changes: { path: string; before: string | null; after: string | null }[];
  mcp_ids: string[];
  ready?: boolean;
  blockers?: { code: string; message: string }[];
}
interface Applied {
  reload: string;
  revision: string;
  source_id?: string;
  file_state: string;
  source_changed: boolean;
  can_rollback: boolean;
  issues: unknown[];
}

interface Props {
  writable: boolean;
  admin: boolean;
  adapters: Adapter[];
  refreshSignal: unknown;
  onDirtyChange?: (dirty: boolean) => void;
  applicationRequest?: { sourceId: string; sequence: number } | null;
  children?: ReactNode;
}
type Tab = "targets" | "apply" | "adapters";
export function AgentSettings(props: Props) {
  const [tab, setTab] = useState<Tab>(
    props.applicationRequest ? "apply" : "targets",
  );
  const [records, setRecords] = useState<Entity[]>([]),
    [targets, setTargets] = useState<TargetView[]>([]),
    [detached, setDetached] = useState<Target[]>([]);
  const [editingTarget, setEditingTarget] = useState<Target | null>(null),
    [adding, setAdding] = useState(false),
    [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const [agent, setAgent] = useState("hermes"),
    [root, setRoot] = useState(""),
    [profile, setProfile] = useState("default"),
    [label, setLabel] = useState("");
  const [discovery, setDiscovery] = useState<Discovery | null>(null),
    [targetId, setTargetId] = useState(""),
    [sourceId, setSourceId] = useState(
      props.applicationRequest?.sourceId ?? "",
    );
  const [preview, setPreview] = useState<Preview | null>(null),
    [applied, setApplied] = useState<Applied | null>(null);
  useUnsavedChanges(dirty, props.onDirtyChange);
  const live = records.filter((e) => !e.heads.every((h) => h.deleted));
  async function reload() {
    const [a, b] = await Promise.all([
      call<{ entities: Entity[] }>("entity.list", { include_deleted: true }),
      call<{ targets: TargetView[]; detached: Target[] }>("target.list"),
    ]);
    setRecords(a.entities);
    setTargets(b.targets);
    setDetached(b.detached);
  }
  useEffect(() => {
    let cancelled = false;
    setPreview(null);
    setApplied(null);
    void Promise.all([
      call<{ entities: Entity[] }>("entity.list", { include_deleted: true }),
      call<{ targets: TargetView[]; detached: Target[] }>("target.list"),
    ])
      .then(([a, b]) => {
        if (!cancelled) {
          setRecords(a.entities);
          setTargets(b.targets);
          setDetached(b.detached);
        }
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [props.refreshSignal]);
  useEffect(() => {
    if (props.applicationRequest) {
      setSourceId(props.applicationRequest.sourceId);
      setTab("apply");
      setPreview(null);
      setApplied(null);
    }
  }, [props.applicationRequest?.sequence]);
  async function act(fn: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  function resetTarget() {
    setEditingTarget(null);
    setAdding(false);
    setDiscovery(null);
    setRoot("");
    setProfile("default");
    setLabel("");
    setDirty(false);
  }
  function move(next: Tab) {
    if (busy || next === tab) return;
    if (dirty && !window.confirm("放弃尚未保存的目标修改？")) return;
    resetTarget();
    setTab(next);
    setPreview(null);
    setApplied(null);
    setError("");
  }
  function editTarget(t: TargetView) {
    if (dirty && !window.confirm("放弃尚未保存的修改？")) return;
    setAdding(true);
    setEditingTarget(t.target);
    setAgent(t.target.agent);
    setRoot(t.target.config_root);
    setProfile(t.target.profile);
    setLabel(t.target.label);
    setDirty(false);
    setDiscovery(
      t.layout
        ? {
            config_root: t.target.config_root,
            profiles: [{ profile: t.target.profile, layout: t.layout }],
          }
        : null,
    );
  }
  async function setAutoUpdate(t: Target, value: boolean) {
    await call("target.settings", {
      id: t.id,
      expected_revision: t.revision,
      auto_update: value,
    });
    setPreview(null);
    await reload();
  }
  function applicationFor(t: TargetView) {
    if (dirty && !window.confirm("放弃尚未保存的目标修改？")) return;
    resetTarget();
    setTargetId(t.target.id);
    setSourceId(t.application?.source_id ?? "");
    setTab("apply");
    setPreview(null);
    setApplied(null);
    setError("");
    void act(async () =>
      setApplied(
        await call<Applied>("configuration.inspect", {
          target_id: t.target.id,
        }),
      ),
    );
  }
  return (
    <ModulePage
      className="agent-settings"
      title="Agent 配置"
      help="登记执行主机上的 agent 实例、profiles 和配置位置。身份、Skills 与 MCP 共用这些位置。"
      tabs={
        <Tabs
          label="Agent 配置"
          value={tab}
          items={[
            { value: "targets", label: "本机实例" },
            { value: "apply", label: "应用与更新" },
            { value: "adapters", label: "适配能力" },
          ]}
          disabled={busy}
          onChange={move}
        />
      }
    >
      {error && (
        <p role="alert" className="notice">
          {error}
        </p>
      )}
      {tab === "targets" && (
        <section className="settings-form">
          <PageActions>
            <HelpTip label="实例位置">
              实例路径与 profile 绑定由每台执行设备分别管理，不随资料库同步。
            </HelpTip>{" "}
            <button
              className="primary"
              disabled={busy || adding || !props.admin || !props.writable}
              onClick={() => {
                resetTarget();
                setAdding(true);
              }}
            >
              添加实例
            </button>
          </PageActions>
          {(adding || editingTarget) && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void act(async () => {
                  const r = await call<{ target: Target }>("target.map", {
                    ...(editingTarget ? { id: editingTarget.id } : {}),
                    expected_revision: editingTarget?.revision ?? "none",
                    target_agent: agent,
                    config_root: discovery!.config_root,
                    profile,
                    label: label.trim() || agent + " / " + profile,
                  });
                  setTargetId(r.target.id);
                  await reload();
                  resetTarget();
                });
              }}
            >
              <h3>{editingTarget ? "编辑本机目标" : "添加本机实例"}</h3>
              <fieldset
                disabled={busy || !props.admin || !props.writable}
                className="identity-editor"
              >
                <label>
                  <span className="agent-field-label">
                    <AgentLogo agent={agent} size={17} /> Agent
                  </span>
                  <select
                    value={agent}
                    onChange={(e) => {
                      setDirty(true);
                      setAgent(e.target.value);
                      setDiscovery(null);
                      setRoot("");
                      setProfile("default");
                    }}
                  >
                    {props.adapters.map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  配置根目录（留空使用默认位置）
                  <input
                    value={root}
                    placeholder="由本机 agent 配置决定"
                    onChange={(e) => {
                      setDirty(true);
                      setRoot(e.target.value);
                      setDiscovery(null);
                    }}
                  />
                </label>
                <DirectoryPicker
                  value={root}
                  onSelect={(path) => {
                    setDirty(true);
                    setRoot(path);
                    setDiscovery(null);
                  }}
                  disabled={busy}
                />
                <button
                  type="button"
                  onClick={() =>
                    void act(async () => {
                      const d = await call<Discovery>("target.discover", {
                        target_agent: agent,
                        ...(root.trim() ? { config_root: root.trim() } : {}),
                      });
                      setDiscovery(d);
                      setProfile(
                        d.profiles.some((p) => p.profile === profile)
                          ? profile
                          : (d.profiles[0]?.profile ?? "default"),
                      );
                    })
                  }
                >
                  查找本机 profiles 与路径
                </button>
                {discovery && (
                  <>
                    <p className="help">配置根：{discovery.config_root}</p>
                    {discovery.profiles.length === 0 ? (
                      <p className="notice">
                        未找到配置目录。先在 agent 中创建
                        profile，或指定实际配置根目录。
                      </p>
                    ) : (
                      <>
                        <label>
                          目标 profile
                          <select
                            value={profile}
                            onChange={(e) => {
                              setProfile(e.target.value);
                              setDirty(true);
                            }}
                          >
                            {discovery.profiles.map((p) => (
                              <option value={p.profile} key={p.profile}>
                                {p.profile === "default"
                                  ? "default（根目录）"
                                  : p.profile}
                              </option>
                            ))}
                          </select>
                        </label>
                        {discovery.profiles.find(
                          (p) => p.profile === profile,
                        ) && (
                          <Paths
                            layout={
                              discovery.profiles.find(
                                (p) => p.profile === profile,
                              )!.layout
                            }
                          />
                        )}
                        <label>
                          目标名称
                          <input
                            value={label}
                            onChange={(e) => {
                              setLabel(e.target.value);
                              setDirty(true);
                            }}
                            placeholder={agent + " / " + profile}
                          />
                        </label>
                        <button className="primary" disabled={!props.writable}>
                          {editingTarget ? "保存目标修改" : "保存本机目标"}
                        </button>
                      </>
                    )}
                  </>
                )}
                {(adding || editingTarget) && (
                  <button
                    type="button"
                    onClick={() => {
                      if (!dirty || window.confirm("放弃尚未保存的目标修改？"))
                        resetTarget();
                    }}
                  >
                    取消配置
                  </button>
                )}
                {editingTarget && (
                  <p className="help">
                    已经投递过的目标可直接改名称；更改配置根或 profile
                    前，请先在「应用与更新」撤回投递。
                  </p>
                )}
                {agent === "codex" && (
                  <p className="help">
                    Codex 命名配置 profile 共用全局身份文件。这里绑定整个
                    CODEX_HOME；不同实例可指定不同配置根。
                  </p>
                )}
                <p className="help">
                  只绑定投递位置，不改变 desktop / gateway 当前连接的实例或
                  profile。远程目标需在实际运行 agent 的设备上配置。
                </p>
              </fieldset>
            </form>
          )}
          <h3>已配置实例</h3>
          {targets.map((t) => (
            <article className="version" key={t.target.id}>
              <div className="detail-title">
                <div>
                  <h4 className="agent-field-label">
                    <AgentLogo agent={t.target.agent} size={18} />{" "}
                    {t.target.label}
                  </h4>
                  <p className="help">
                    {t.target.agent} / {t.target.profile}
                  </p>
                </div>
                <div className="form-actions">
                  <button
                    disabled={busy || !props.admin}
                    onClick={() => applicationFor(t)}
                  >
                    管理应用
                  </button>
                  <button
                    disabled={busy || !props.admin || !props.writable}
                    onClick={() => editTarget(t)}
                  >
                    编辑目标
                  </button>
                  <button
                    className="danger"
                    disabled={busy || !props.admin || !props.writable}
                    onClick={() => {
                      if (
                        !window.confirm(
                          `解除「${t.target.label}」的绑定？只移除 Continuo 管理关系，原生身份文件、skills、References 和撤回备份都保留。`,
                        )
                      )
                        return;
                      void act(async () => {
                        await call("target.remove", {
                          id: t.target.id,
                          expected_revision: t.target.revision,
                          confirm_detach: true,
                        });
                        if (editingTarget?.id === t.target.id) resetTarget();
                        if (targetId === t.target.id) {
                          setTargetId("");
                          setPreview(null);
                          setApplied(null);
                        }
                        await reload();
                      });
                    }}
                  >
                    解除绑定
                  </button>
                </div>
              </div>
              <p className="help">
                {t.application
                  ? `已登记应用：${records.find((e) => e.id === t.application!.source_id)?.heads[0].name ?? "来源已删除或缺失"}`
                  : "尚未应用身份或预设"}
              </p>
              <label className="binding-choice">
                <input
                  type="checkbox"
                  aria-label={`保存后自动更新 ${t.target.label}`}
                  checked={t.target.auto_update}
                  disabled={busy || !props.admin || !props.writable}
                  onChange={(e) =>
                    void act(() => setAutoUpdate(t.target, e.target.checked))
                  }
                />
                保存来源后自动更新此实例（不自动重启 agent）
              </label>
              {t.layout ? (
                <details className="target-paths">
                  <summary>文件位置</summary>
                  <Paths layout={t.layout} />
                </details>
              ) : (
                <p className="notice">{t.error?.message}</p>
              )}
            </article>
          ))}
          {targets.length === 0 && (
            <p className="empty">还没有配置本机实例。</p>
          )}
          {detached.length > 0 && (
            <details className="source-file">
              <summary>已解除的目标 · {detached.length}</summary>
              <p className="help">恢复管理关系不会重新写入 agent 文件。</p>
              {detached.map((t) => (
                <div className="detached-target" key={t.id}>
                  <span>
                    {t.label}
                    <small>
                      {t.agent} / {t.profile}
                    </small>
                  </span>
                  <button
                    disabled={busy || !props.admin || !props.writable}
                    onClick={() =>
                      void act(async () => {
                        await call("target.restore", {
                          id: t.id,
                          expected_revision: t.revision,
                        });
                        await reload();
                      })
                    }
                  >
                    恢复绑定
                  </button>
                </div>
              ))}
            </details>
          )}
        </section>
      )}
      {tab === "apply" && (
        <section className="native-deployment settings-form">
          <h2>应用到 agent / profile</h2>
          <p className="help">
            预览后写入原生文件。继续使用原来的 desktop，无需通过 Continuo 启动
            agent。
          </p>
          <fieldset disabled={busy || !props.admin} className="identity-editor">
            <label>
              身份或预设
              <select
                value={sourceId}
                onChange={(e) => {
                  setSourceId(e.target.value);
                  setPreview(null);
                  setApplied(null);
                }}
              >
                <option value="">选择内容…</option>
                {live
                  .filter(
                    (e) =>
                      ["identity", "preset"].includes(e.kind) && !e.conflicted,
                  )
                  .map((e) => (
                    <option key={e.id} value={e.id}>
                      {e.kind === "preset" ? "预设" : "身份"} ·{" "}
                      {e.heads[0].name}
                    </option>
                  ))}
              </select>
            </label>
            <label>
              本机投递目标
              <select
                value={targetId}
                onChange={(e) => {
                  const id = e.target.value;
                  setTargetId(id);
                  setPreview(null);
                  setApplied(null);
                  if (id)
                    void act(async () =>
                      setApplied(
                        await call<Applied>("configuration.inspect", {
                          target_id: id,
                        }),
                      ),
                    );
                }}
              >
                <option value="">选择 agent / profile…</option>
                {targets.map((t) => (
                  <option
                    key={t.target.id}
                    value={t.target.id}
                    disabled={!t.available}
                  >
                    {t.target.label} · {t.target.agent} / {t.target.profile}
                    {!t.available ? "（不可用）" : ""}
                  </option>
                ))}
              </select>
            </label>
            {targets.find((t) => t.target.id === targetId) && (
              <label className="binding-choice">
                <input
                  type="checkbox"
                  disabled={busy || !props.writable}
                  checked={
                    targets.find((t) => t.target.id === targetId)!.target
                      .auto_update
                  }
                  onChange={(e) =>
                    void act(() =>
                      setAutoUpdate(
                        targets.find((t) => t.target.id === targetId)!.target,
                        e.target.checked,
                      ),
                    )
                  }
                />
                保存来源后自动更新此实例（不自动重启 agent）
              </label>
            )}
            {targets.find((t) => t.target.id === targetId)?.layout && (
              <Paths
                layout={targets.find((t) => t.target.id === targetId)!.layout!}
              />
            )}
            <div className="form-actions">
              <button
                disabled={!sourceId || !targetId}
                onClick={() =>
                  void act(async () => {
                    setPreview(
                      await call<Preview>("identity.bundle_preview", {
                        id: sourceId,
                        scope_id: `target:${targetId}`,
                      }),
                    );
                    setApplied(null);
                  })
                }
              >
                预览文件差异
              </button>
              <button
                disabled={!targetId}
                onClick={() =>
                  void act(async () => {
                    setPreview(null);
                    setApplied(
                      await call<Applied>("configuration.inspect", {
                        target_id: targetId,
                      }),
                    );
                  })
                }
              >
                检查投递状态
              </button>
            </div>
          </fieldset>
          {targets.length === 0 && (
            <p className="notice">
              先在「本机实例」添加配置位置，再选择身份或预设。
            </p>
          )}
          {!props.admin && (
            <p className="notice">当前入口未授权管理本机配置。</p>
          )}
          {preview && (
            <div className="native-preview">
              {preview.blockers?.map((b, i) => (
                <p role="alert" className="notice error" key={i}>
                  {b.message}
                </p>
              ))}
              <h3>常驻提示词 · {preview.target.label}</h3>
              <pre>{preview.resident_instructions}</pre>
              <p>
                {preview.reference_index.length} 份 References、
                {preview.skill_index.length} 项 skills：正文单独落盘，按需读取。
              </p>
              {preview.mcp_ids.length > 0 && (
                <p className="notice">
                  关联 {preview.mcp_ids.length} 个
                  MCP；完整应用会安装关联连接，手动停用的连接保持停用。
                </p>
              )}
              {preview.changes.map((ch) => (
                <details key={ch.path}>
                  <summary>
                    {ch.after === null
                      ? "移除旧资源"
                      : ch.before === null
                        ? "新建"
                        : "更新"}{" "}
                    · {ch.path}
                  </summary>
                  <div className="native-diff">
                    <div>
                      <h4>修改前</h4>
                      <pre>{ch.before ?? "（不存在）"}</pre>
                    </div>
                    <div>
                      <h4>修改后</h4>
                      <pre>{ch.after ?? "（删除文件）"}</pre>
                    </div>
                  </div>
                </details>
              ))}
              <button
                className="primary"
                disabled={
                  busy ||
                  dirty ||
                  !props.writable ||
                  !props.admin ||
                  preview.ready === false
                }
                onClick={() =>
                  void act(async () => {
                    const r = await call<Applied>("identity.bundle_apply", {
                      id: preview.source_id,
                      scope_id: `target:${preview.target.id}`,
                      plan_digest: preview.plan_digest,
                      confirm_apply: true,
                    });
                    setPreview(null);
                    setApplied(r);
                    await reload();
                  })
                }
              >
                应用上述文件修改
              </button>
              <p className="help">
                保留非 Continuo 内容。不切换运行中的 profile，不自动重启会话。
              </p>
            </div>
          )}
          {applied && (
            <div className="identity-check">
              <h3>
                {
                  (
                    {
                      not_applied: "尚未投递",
                      applied: "原生文件已更新",
                      modified: "检测到外部文件变化",
                      recovery_required: "上次投递需要恢复",
                    } as Record<string, string>
                  )[applied.file_state]
                }
              </h3>
              {applied.source_id && (
                <p className="help">
                  已应用来源：
                  {records.find((e) => e.id === applied.source_id)?.heads[0]
                    .name ?? "来源已删除或缺失"}
                </p>
              )}
              {applied.source_changed && (
                <p className="notice">
                  来源已有新版本，重新预览并应用后更新文件。
                </p>
              )}
              <p>
                {applied.reload === "on_next_resource_read"
                  ? "资料正文已更新，下次读取文件即可获得新内容；当前会话中已加载的旧内容仍保留。"
                  : "当前会话加载尚未验证。请在对应 profile 中开始新会话，必要时重启 agent / gateway 后生效。"}
              </p>
              {applied.issues.length > 0 && (
                <pre>{JSON.stringify(applied.issues, null, 2)}</pre>
              )}
              {applied.can_rollback && (
                <button
                  disabled={
                    busy ||
                    !props.writable ||
                    !props.admin ||
                    applied.file_state !== "applied"
                  }
                  onClick={() => {
                    if (
                      window.confirm(
                        "回滚最近一次投递？仅在文件未被外部改动时执行。",
                      )
                    )
                      void act(async () => {
                        setApplied(
                          await call<Applied>("configuration.rollback", {
                            target_id: targetId,
                            expected_revision: applied.revision,
                          }),
                        );
                        setPreview(null);
                        await reload();
                      });
                  }}
                >
                  回滚最近一次投递
                </button>
              )}
            </div>
          )}
        </section>
      )}
      {tab === "adapters" && (
        <>
          <div className="adapter-grid">
            {props.adapters.map((a) => (
              <article className="adapter-card" key={a.id}>
                <h2 className="agent-field-label">
                  <AgentLogo agent={a.id} size={24} /> {a.name}
                </h2>
                <p>原生配置适配器</p>
                <small>
                  具体操作能力由适配器声明；账号登录与当前会话加载需分别确认。
                </small>
                <details>
                  <summary>查看接口能力</summary>
                  <pre>{JSON.stringify(a.capabilities, null, 2)}</pre>
                </details>
              </article>
            ))}
          </div>
          {props.children}
        </>
      )}
    </ModulePage>
  );
}
function Paths({ layout }: { layout: Layout }) {
  return (
    <dl className="native-paths">
      <dt>Profile 配置目录</dt>
      <dd>{layout.profile_home}</dd>
      <dt>原生身份文件</dt>
      <dd>{layout.instruction_path}</dd>
      <dt>指令加载位置</dt>
      <dd>
        {(
          {
            native_user_instructions: "常驻用户指令",
            global_developer_instructions: "全局开发者指令",
            system_identity: "系统身份指令",
          } as Record<string, string>
        )[layout.instruction_scope ?? ""] ?? "由适配器声明"}
      </dd>
      <dt>Skills 目录</dt>
      <dd>{layout.skills_path}</dd>
      <dt>References 目录</dt>
      <dd>{layout.references_path}</dd>
    </dl>
  );
}
