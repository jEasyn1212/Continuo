import { useCallback, useEffect, useState } from "react";
import { Adapter, call, Entity } from "./api";
import { IdentityWorkspace } from "./IdentityWorkspace";
import { Icon, Tabs, ModulePage, PageActions, HelpTip, PageTitle } from "./ui";
import { SourceFile } from "./SourceFile";
import { useUnsavedChanges } from "./useUnsavedChanges";
import {
  IdentityInstallations,
  type IdentitySelection,
} from "./IdentityInstallations";
import {
  useDiscardConfirmation,
  useConfirmation,
} from "./useDiscardConfirmation";

type Tab = "identity" | "prompt" | "reference" | "preset";
const labels = {
  identity: "身份",
  prompt: "提示词",
  reference: "References",
  preset: "预设",
};
interface Draft {
  id?: string;
  revision?: string;
  heads?: string[];
  name: string;
  data: Record<string, unknown>;
}
interface Props {
  embedded?: boolean;
  onConfigureAgents?: () => void;
  onConfigureWorkspace?: () => void;
  onBusyChange?: (busy: boolean) => void;
  mode?: "identity" | "preset";
  onApply?: (id: string) => void;
  writable: boolean;
  admin: boolean;
  adapters: Adapter[];
  refreshSignal: unknown;
  onChange: () => Promise<void>;
  onDirtyChange?: (dirty: boolean) => void;
}
export function IdentityLibrary(props: Props) {
  const [tab, setTab] = useState<Tab>(
      props.mode === "preset" ? "preset" : "identity",
    ),
    [records, setRecords] = useState<Entity[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null),
    [dirty, setDirty] = useState(false),
    [childDirty, setChildDirty] = useState(false),
    [childBusy, setChildBusy] = useState(false);
  const [query, setQuery] = useState("");
  const [updateNotice, setUpdateNotice] = useState("");
  const [busy, setBusy] = useState(false),
    [error, setError] = useState(""),
    [selected, setSelected] = useState<string | null>(null);
  const discard = useDiscardConfirmation();
  const remove = useConfirmation("删除这份资料？", "删除资料", "保留资料");
  useUnsavedChanges(dirty || childDirty, props.onDirtyChange);
  useEffect(() => {
    props.onBusyChange?.(busy || childBusy);
    return () => props.onBusyChange?.(false);
  }, [busy, childBusy, props.onBusyChange]);
  const live = records.filter((e) => !e.heads.every((h) => h.deleted)),
    current = live.find((e) => e.id === selected);
  async function reload() {
    setRecords(
      (
        await call<{ entities: Entity[] }>("entity.list", {
          include_deleted: true,
        })
      ).entities,
    );
  }
  useEffect(() => {
    let cancelled = false;
    void call<{ entities: Entity[] }>("entity.list", { include_deleted: true })
      .then((a) => {
        if (!cancelled) setRecords(a.entities);
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [props.refreshSignal]);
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
  async function move(next: Tab) {
    if (busy || childBusy || next === tab) return;
    if (
      (dirty || childDirty) &&
      !(await discard.confirm("切换将放弃尚未保存的资料修改。"))
    )
      return;
    setTab(next);
    setQuery("");
    setDraft(null);
    setDirty(false);
    setChildDirty(false);
    setSelected(null);
    setError("");
  }
  function edit(e?: Entity, index = 0) {
    const h = e?.heads[index];
    setDraft({
      id: e?.id,
      revision: h?.revision,
      heads: e?.conflicted ? e.heads.map((h) => h.revision) : undefined,
      name: h?.name ?? "",
      data: h
        ? { ...h.data }
        : tab === "preset"
          ? {
              description: "",
              identity_id: null,
              prompt_ids: [],
              reference_ids: [],
              capability_ids: [],
              mcp_ids: [],
            }
          : { description: "", body: "" },
    });
    setDirty(false);
  }
  function field(key: string, value: unknown) {
    setDraft((d) => (d ? { ...d, data: { ...d.data, [key]: value } } : d));
    setDirty(true);
  }
  function choices(kind: string, key: string, title: string) {
    if (!draft) return null;
    const ids = (draft.data[key] as string[] | undefined) ?? [];
    return (
      <fieldset className="binding-field">
        <legend>{title}</legend>
        {records
          .filter(
            (e) =>
              e.kind === kind &&
              (!e.heads.every((h) => h.deleted) || ids.includes(e.id)),
          )
          .map((e) => (
            <label className="binding-choice" key={e.id}>
              <input
                type="checkbox"
                checked={ids.includes(e.id)}
                disabled={
                  (e.conflicted || e.heads[0].deleted) && !ids.includes(e.id)
                }
                onChange={(ev) =>
                  field(
                    key,
                    ev.target.checked
                      ? [...ids, e.id]
                      : ids.filter((id) => id !== e.id),
                  )
                }
              />
              <span>
                {e.heads[0].name}
                {(e.conflicted || e.heads[0].deleted) && "（不可用）"}
              </span>
            </label>
          ))}
        {ids
          .filter((id) => !records.some((e) => e.id === id))
          .map((id) => (
            <label key={id}>
              <input
                type="checkbox"
                checked
                onChange={() =>
                  field(
                    key,
                    ids.filter((i) => i !== id),
                  )
                }
              />
              缺失记录 {id}
            </label>
          ))}
      </fieldset>
    );
  }
  async function updateApplied(id: string) {
    setUpdateNotice("");
    if (!props.admin || !props.writable) return;
    const r = await call<{
      results: { ok: boolean; error?: { message: string } }[];
    }>("configuration.refresh", { changed_id: id });
    if (r.results.length) {
      setUpdateNotice(
        r.results.filter((x) => x.ok).length +
          " 个已应用目标的文件已更新。常驻指令变化需新会话或重载；资料正文变化下次读取可见。" +
          r.results
            .filter((x) => !x.ok)
            .map((x) => " 更新受阻：" + x.error?.message)
            .join(""),
      );
    }
  }
  async function save() {
    if (!draft) return;
    const result = await call<Entity>(
      draft.heads
        ? "entity.resolve"
        : draft.id
          ? "entity.update"
          : "entity.create",
      {
        ...(draft.id ? { id: draft.id } : { kind: tab }),
        name: draft.name.trim(),
        data: draft.data,
        ...(draft.heads
          ? { expected_heads: draft.heads, deleted: false }
          : draft.id
            ? { expected_revision: draft.revision }
            : {}),
      },
    );
    setSelected(result.id);
    setDraft(null);
    setDirty(false);
    await updateApplied(result.id);
    await reload();
    await props.onChange();
  }
  return (
    <div className="identity-center">
      {!props.embedded && (
        <div className="page-heading">
          <PageTitle
            title={props.mode === "preset" ? "预设" : "身份"}
            help="组合身份、提示词、按需 References、Skills 与 MCP。应用位置在 Agent 配置中管理。"
          />
        </div>
      )}
      {props.mode !== "preset" && (
        <Tabs
          label="身份"
          value={tab}
          items={(["identity", "prompt", "reference"] as Tab[]).map((t) => ({
            value: t,
            label: labels[t],
          }))}
          disabled={busy || childBusy}
          onChange={move}
        />
      )}
      {updateNotice && (
        <p role="status" className="notice">
          {updateNotice}
        </p>
      )}
      {error && (
        <p role="alert" className="notice">
          {error}
        </p>
      )}
      {tab === "identity" ? (
        <IdentityWorkspace
          {...props}
          compact
          onDirtyChange={setChildDirty}
          onBusyChange={setChildBusy}
          onSaved={updateApplied}
          onApply={props.onApply}
        />
      ) : (
        <div className="entity-workspace">
          <section className="entity-list">
            <h2>
              {labels[tab]}
              <span>{live.filter((e) => e.kind === tab).length}</span>
            </h2>
            <input
              className="identity-search"
              aria-label={`搜索${labels[tab]}`}
              placeholder="搜索名称或说明…"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <PageActions>
              <button
                className="list-create"
                disabled={busy || !props.writable}
                onClick={async () => {
                  if (
                    dirty &&
                    !(await discard.confirm("新建资料将放弃未保存内容。"))
                  )
                    return;
                  setSelected(null);
                  edit();
                }}
              >
                <Icon name="plus" size={14} />
                新建{labels[tab]}
              </button>
            </PageActions>
            {live
              .filter(
                (e) =>
                  e.kind === tab &&
                  e.heads.some((h) =>
                    `${h.name} ${h.data.description ?? ""}`
                      .toLowerCase()
                      .includes(query.toLowerCase()),
                  ),
              )
              .map((e) => (
                <button
                  className={selected === e.id ? "entity selected" : "entity"}
                  disabled={busy}
                  key={e.id}
                  onClick={async () => {
                    if (
                      dirty &&
                      !(await discard.confirm("切换资料将放弃未保存内容。"))
                    )
                      return;
                    setSelected(e.id);
                    setDraft(null);
                    setDirty(false);
                  }}
                >
                  <strong>{e.heads[0].name}</strong>
                  <small>
                    {e.conflicted
                      ? "需合并并发版本"
                      : String(e.heads[0].data.description ?? "")}
                  </small>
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
                <fieldset disabled={busy} className="identity-editor">
                  <h2>
                    {draft.heads ? "合并版本" : draft.id ? "编辑" : "新建"}
                    {labels[tab]}
                  </h2>
                  <label>
                    名称
                    <input
                      required
                      value={draft.name}
                      onChange={(e) => {
                        setDraft({ ...draft, name: e.target.value });
                        setDirty(true);
                      }}
                    />
                  </label>
                  <label>
                    {tab === "reference" ? "什么时候读取这份资料" : "用途说明"}
                    <textarea
                      rows={2}
                      value={String(draft.data.description ?? "")}
                      onChange={(e) => field("description", e.target.value)}
                    />
                  </label>
                  {tab === "preset" ? (
                    <>
                      <label>
                        组合身份
                        <select
                          value={String(draft.data.identity_id ?? "")}
                          onChange={(e) =>
                            field("identity_id", e.target.value || null)
                          }
                        >
                          <option value="">不指定身份</option>
                          {live
                            .filter((e) => e.kind === "identity")
                            .map((e) => (
                              <option
                                key={e.id}
                                value={e.id}
                                disabled={e.conflicted}
                              >
                                {e.heads[0].name}
                              </option>
                            ))}
                        </select>
                      </label>
                      {choices("prompt", "prompt_ids", "额外常驻提示词")}
                      {choices(
                        "reference",
                        "reference_ids",
                        "References · 按需",
                      )}
                      {choices(
                        "capability",
                        "capability_ids",
                        "Skills / 能力 · 按需",
                      )}
                      {choices("mcp", "mcp_ids", "MCP 关联")}
                    </>
                  ) : (
                    <label>
                      {tab === "prompt"
                        ? "常驻提示词正文"
                        : "参考正文 · 不进入常驻提示词"}
                      <textarea
                        rows={14}
                        value={String(draft.data.body ?? "")}
                        onChange={(e) => field("body", e.target.value)}
                      />
                    </label>
                  )}
                  <p className="help">
                    {tab === "reference"
                      ? "索引只含名称、用途和读取路径。AI 用到时才读取正文。"
                      : "保存后组合到身份或预设，再应用到本机 agent / profile。"}
                  </p>
                  <div className="form-actions">
                    <button
                      type="button"
                      onClick={async () => {
                        if (
                          !dirty ||
                          (await discard.confirm("取消编辑将放弃未保存内容。"))
                        ) {
                          setDraft(null);
                          setDirty(false);
                        }
                      }}
                    >
                      取消
                    </button>
                    <button
                      className="primary"
                      disabled={!props.writable || !draft.name.trim()}
                    >
                      保存{labels[tab]}
                    </button>
                  </div>
                </fieldset>
              </form>
            ) : current ? (
              <>
                <h2>{current.heads[0].name}</h2>
                <SourceFile
                  id={current.id}
                  revision={current.heads.map((h) => h.revision).join(",")}
                />
                {current.heads.map((h, i) => (
                  <article className="version" key={h.revision}>
                    <p>{String(h.data.description ?? "")}</p>
                    {tab === "preset" ? (
                      <dl className="preset-summary">
                        {[
                          "identity_id",
                          "prompt_ids",
                          "reference_ids",
                          "capability_ids",
                          "mcp_ids",
                        ].map((key) => {
                          const ids =
                            typeof h.data[key] === "string"
                              ? [h.data[key] as string]
                              : Array.isArray(h.data[key])
                                ? (h.data[key] as string[])
                                : [];
                          return (
                            <div key={key}>
                              <dt>
                                {
                                  {
                                    identity_id: "身份",
                                    prompt_ids: "提示词",
                                    reference_ids: "References",
                                    capability_ids: "技能",
                                    mcp_ids: "MCP",
                                  }[key]
                                }
                              </dt>
                              <dd>
                                {ids.length
                                  ? ids
                                      .map(
                                        (id) =>
                                          records.find((r) => r.id === id)
                                            ?.heads[0].name ?? "缺失资源",
                                      )
                                      .join(" · ")
                                  : "未关联"}
                              </dd>
                            </div>
                          );
                        })}
                      </dl>
                    ) : (
                      <pre>{String(h.data.body ?? "")}</pre>
                    )}
                    {current.conflicted && (
                      <button
                        disabled={busy || !props.writable}
                        onClick={() => edit(current, i)}
                      >
                        以此版本编辑合并
                      </button>
                    )}
                  </article>
                ))}
                {!current.conflicted && (
                  <div className="form-actions">
                    {tab === "preset" && props.onApply && (
                      <button
                        disabled={busy || !props.admin}
                        onClick={() => props.onApply!(current.id)}
                      >
                        应用到…
                      </button>
                    )}
                    <button
                      disabled={busy || !props.writable}
                      onClick={() => edit(current)}
                    >
                      编辑
                    </button>
                    <button
                      disabled={busy || !props.writable}
                      onClick={async () => {
                        if (
                          await remove.confirm(
                            "删除记录？历史保留，相关身份或预设需修复。",
                          )
                        )
                          void act(async () => {
                            await call("entity.delete", {
                              id: current.id,
                              expected_revision: current.heads[0].revision,
                            });
                            setSelected(null);
                            await reload();
                            await props.onChange();
                          });
                      }}
                    >
                      删除…
                    </button>
                  </div>
                )}
              </>
            ) : (
              <div className="empty">
                <h3>选择或创建{labels[tab]}</h3>
                <p>
                  {tab === "reference"
                    ? "额外信息按需读取，正文不占常驻提示词。"
                    : "组合可以复用的内容。"}
                </p>
              </div>
            )}
          </section>
        </div>
      )}
      {discard.confirmation}
      {remove.confirmation}
    </div>
  );
}

export function IdentityCenter(props: Props) {
  const [tab, setTab] = useState("install"),
    [dirty, setDirty] = useState(false),
    [busy, setBusy] = useState(false),
    [selection, setSelection] = useState<IdentitySelection | undefined>();
  const discard = useDiscardConfirmation();
  const reportBusy = useCallback(
    (value: boolean) => {
      setBusy(value);
      props.onBusyChange?.(value);
    },
    [props.onBusyChange],
  );
  const reportDirty = useCallback(
    (value: boolean) => {
      setDirty(value);
      props.onDirtyChange?.(value);
    },
    [props.onDirtyChange],
  );
  if (props.mode === "preset")
    return (
      <ModulePage
        title="预设"
        help="把身份、提示词、按需资料、Skills 和 MCP 组合成独立预设。"
        tabs={null}
      >
        <IdentityLibrary {...props} embedded />
      </ModulePage>
    );
  async function navigate(next: string) {
    if (
      busy ||
      next === tab ||
      (dirty && !(await discard.confirm("切换将放弃尚未保存的身份资料修改。")))
    )
      return;
    reportDirty(false);
    setTab(next);
  }
  return (
    <ModulePage
      className="capability-center identity-install-center"
      title="身份"
      help="查看 agent 的当前原生文件，预览身份组合生成的文件，确认差异后应用。提示词常驻加载，References 按需读取。"
      tabs={
        <Tabs
          label="身份页面"
          value={tab}
          disabled={busy}
          onChange={(next) => void navigate(next)}
          items={[
            { value: "install", label: "安装" },
            { value: "library", label: "仓库" },
          ]}
        />
      }
    >
      <div role="tabpanel">
        {tab === "install" ? (
          <IdentityInstallations
            {...props}
            initialSelection={selection}
            onSelectionChange={setSelection}
            onBusyChange={reportBusy}
            onLibrary={() => setTab("library")}
          />
        ) : (
          <IdentityLibrary
            {...props}
            embedded
            onBusyChange={reportBusy}
            onDirtyChange={reportDirty}
            onApply={(id) => {
              setSelection((old) => ({ ...old, sourceId: id }));
              setTab("install");
            }}
          />
        )}
      </div>
      {discard.confirmation}
    </ModulePage>
  );
}
