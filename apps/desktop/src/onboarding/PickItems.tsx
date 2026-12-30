import { Fragment, useMemo, useState } from "react";
import {
  AgentLabel,
  agentName,
  call,
  ErrorNotice,
  type Instance,
  PathText,
  place,
  Reload,
  Said,
  useAgents,
  useShell,
  oneLine,
  visible,
} from "../common";
import {
  agentNames,
  COMMON,
  effectNames,
  encryptable,
  KINDS,
  plural,
  setName,
  SKIPS,
  suggestionText,
  useName,
} from "./labels";
import { Both, Held, Side } from "./Held";
import type { Pick, Progress, Update } from "./progress";
import { isExternal, Vendors, VendorSource } from "./Vendors";
import { Needs, useFresh } from "./steps";
import type {
  VendorView,
  BatchPreview,
  Destination,
  Difference,
  Item,
  SourceView,
} from "./types";
import { isId } from "./validate";

export const sourceKey = (i: Instance) =>
  `${i.agent}#${i.home}#${i.native_profile ?? ""}`;
const ASIDE: Record<NonNullable<Instance["aside"]>, string> = {
  backup: "名字像备份或副本",
  dated: "名字带日期，像备份",
  other_tool: "名字像别的工具的文件夹",
  unclear: "看不出是不是在用",
};
/** What may not be in use is only read when the person says so, the rest unless they say no. */
const reads = (i: Instance, { excluded, added }: Progress) =>
  !i.refused &&
  (i.aside ? added.includes(sourceKey(i)) : !excluded.includes(sourceKey(i)));
/** The configurations to read, in the order the service answers about them. */
export const included = (instances: Instance[], progress: Progress) =>
  instances.filter((i) => reads(i, progress));
/** Those of them the service answers about in `sources`: without what it refused. */
export const answered = (
  instances: Instance[],
  progress: Progress,
  found: BatchPreview,
) =>
  included(instances, progress).filter(
    (_, at) => !found.refused?.some((r) => r.source === at),
  );
export const sourcesOf = (instances: Instance[], progress: Progress) =>
  included(instances, progress).map((i) => ({
    agent: i.agent,
    root: i.home,
    ...(i.native_profile && { native_profile: i.native_profile }),
    ...(progress.personas[sourceKey(i)] && {
      persona: progress.personas[sourceKey(i)],
    }),
  }));

/** The folders of third-party skills the person opened, for the configurations still read. */
export function vendorsOf(instances: Instance[], progress: Progress) {
  const agents = new Set(included(instances, progress).map((i) => i.agent));
  return Object.entries(progress.vendors)
    .map(([id, grant]) => ({
      id,
      ...grant,
      sources: grant.sources.filter((s) => agents.has(s.agent)),
    }))
    .filter((grant) => grant.sources.length > 0);
}

/** The service's proposal; what it marks for attention waits for the person. */
export function pickOf(item: Item, saved: Partial<Pick> | undefined): Pick {
  const { column, set } = item.column;
  const defaults = Object.fromEntries(
    item.secrets
      .filter((s) => !s.uncertain)
      .map((s) => [s.key, "encrypted" as const]),
  );
  const pick = {
    // What would stop working is for the person to bring in.
    on: (column === "common" || column === "persona") && !item.grant_warning,
    id: item.id,
    set: item.suggestion?.set ?? set ?? COMMON,
    only: item.suggestion?.only ?? [],
    encrypt: false,
    ...saved,
    secrets: { ...defaults, ...saved?.secrets },
  };
  // Its text would change, so only the person's own tick for exactly that brings it in.
  const agreed = !item.quote || !!saved?.quote_description;
  return { ...pick, on: pick.on && item.selectable && agreed };
}

/** Uncertain fields on ticked connections that have no choice yet. */
export function undecidedSecrets(items: Item[], picks: Progress["picks"]) {
  const missing: Record<string, string[]> = {};
  for (const item of items) {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) continue;
    const fields = item.secrets
      .filter((s) => s.uncertain && !pick.secrets?.[s.key])
      .map((s) => s.field);
    if (fields.length > 0) missing[item.key] = fields;
  }
  return missing;
}

/** What `import.batch_preview` and `import.batch_commit` take, from the ticked items. */
export function choicesOf(items: Item[], picks: Progress["picks"]) {
  return Object.fromEntries(
    items
      .map((item) => [item, pickOf(item, picks[item.key])] as const)
      .filter(([, pick]) => pick.on)
      .map(([item, { id, set, only, encrypt, secrets }]) => {
        const chosen = Object.fromEntries(
          Object.entries(secrets ?? {}).filter(([, v]) => Boolean(v)),
        );
        return [
          item.key,
          {
            id,
            set,
            ...(only?.length && { only }),
            ...(encryptable(item) && encrypt && { encrypt }),
            ...(item.secrets.length > 0 && { secrets: chosen }),
            ...(item.quote && { quote_description: true }),
          },
        ];
      }),
  );
}

/** Why the ticked names cannot be used, by item. */
export function nameProblems(
  items: Item[],
  picks: Progress["picks"],
  /** Items whose found name means something else in the library. */
  taken: Record<string, unknown> = {},
) {
  const seen = new Map<string, string>();
  const problems: Record<string, string> = {};
  for (const item of items) {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) continue;
    const name = `${item.kind}/${pick.id}`;
    if (!isId(pick.id))
      problems[item.key] =
        "只能用小写字母、数字和短横线，以字母开头，最多 64 个字。";
    else if (item.key in taken && pick.id === item.id)
      problems[item.key] =
        "库里已经有这个名字。换一个名字，两份就都留着；库里的那份不会被改。";
    else if (seen.has(name))
      problems[item.key] = problems[seen.get(name)!] = "和另一项重名了。";
    seen.set(name, item.key);
  }
  return problems;
}

/** Read, but not in the layout yet. */
export const unbound = (views: SourceView[]) =>
  views.filter((view) => view.bound === false);
export const viewName = ({ agent, native_profile, root }: SourceView) =>
  `${agentName(agent)}（${native_profile ?? place(root)}）`;

/** The agents found on this machine, and which of them to take content from. */
export function FoundAgents({
  progress,
  update,
  found,
  onReload,
  more,
}: {
  progress: Progress;
  update: Update;
  /** What the service takes each included configuration for; without it, no such choice. */
  found?: BatchPreview;
  onReload?: () => void;
  /** A later batch: say which are new, and leave the others as the layout has them. */
  more?: boolean;
}) {
  const { instances, unseen, loading, scanError, reload } = useAgents();
  const read = found ? answered(instances, progress, found) : [];
  const refusedNow = new Map(
    found?.refused?.map((r) => [included(instances, progress)[r.source], r]),
  );
  return (
    <section className="ob-block" aria-label="这台电脑上的 agent">
      <div className="ob-head">
        <h3>这台电脑上的 agent</h3>
        <Reload
          loading={loading}
          onClick={() => {
            reload();
            onReload?.();
          }}
        />
      </div>
      {scanError ? (
        <ErrorNotice error={scanError} retry={reload} />
      ) : instances.length ? (
        <ul className="ob-group">
          {instances.map((instance) => {
            const key = sourceKey(instance);
            const on = reads(instance, progress);
            const list = instance.aside ? "added" : "excluded";
            const view = found?.sources[read.indexOf(instance)];
            const refused = instance.refused ?? refusedNow.get(instance);
            return (
              <li key={key}>
                <label className="ob-check">
                  <input
                    type="checkbox"
                    checked={on}
                    disabled={!!instance.refused}
                    onChange={() =>
                      update({
                        [list]: progress[list].includes(key)
                          ? progress[list].filter((k) => k !== key)
                          : [...progress[list], key],
                      })
                    }
                  />
                  <span>
                    <AgentLabel
                      agent={instance.agent}
                      landing={instance.native_profile}
                    />
                    <small>
                      <PathText path={instance.home} />
                    </small>
                    {more && view && (
                      <span className={view.bound ? "tag" : "tag done"}>
                        {view.bound ? "已经在布局里" : "新的，会接上"}
                      </span>
                    )}
                    {instance.aside && (
                      <span className="tag">
                        {ASIDE[instance.aside]}，默认不勾
                      </span>
                    )}
                    {instance.asking ? (
                      <span className="tag">正在问版本</span>
                    ) : instance.read_only ? (
                      <span className="tag warn">
                        {instance.version
                          ? "这个版本只能导入，不能写入"
                          : instance.no_answer
                            ? "这次没有问到版本，重新查找一次就好"
                            : "认不出版本，只能导入，不能写入"}
                      </span>
                    ) : null}
                    {refused && (
                      <span className="tag warn">这份导入不了，其他的照常</span>
                    )}
                  </span>
                </label>
                {refused ? (
                  <small className="ob-more muted">
                    <PathText path={refused.path} />：{refused.reason}
                  </small>
                ) : (
                  <SharedSkills
                    instance={instance}
                    ticked={instances.filter((i) => reads(i, progress))}
                    more={more}
                  />
                )}
                {view && !(more && view.bound) && (
                  <Persona
                    name={instance.native_profile ?? place(instance.home)}
                    view={view}
                    onChange={(persona) =>
                      update((old) => ({
                        personas: { ...old.personas, [key]: persona },
                      }))
                    }
                  />
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p role="status" className="muted">
          {loading ? "正在查找…" : "没有找到能导入的 agent 配置。"}
        </p>
      )}
      {unseen.length > 0 && (
        <div className="notice warn" role="status">
          <p>这些位置这次没能看，别的照常列出：</p>
          <ul className="bullets">
            {unseen.map(({ agent, path, reason }) => (
              <li key={`${agent}${path}`}>
                {agent && (
                  <>
                    <AgentLabel agent={agent} />{" "}
                  </>
                )}
                <PathText path={path} /> {oneLine(reason)}。
              </li>
            ))}
          </ul>
          <p>处理好以后，点上面的「刷新」再找一次。</p>
        </div>
      )}
    </section>
  );
}

/** Two configurations with one skills directory: whoever gives one of them a skill gives it to
 * both, which the confirmation then asks about. Said here, before anything is ticked. */
function SharedSkills({
  instance,
  ticked,
  more,
}: {
  instance: Instance;
  ticked: Instance[];
  more?: boolean;
}) {
  if (!instance.skills_with?.length) return null;
  const home = instance.skills_home;
  const alone =
    !more &&
    home &&
    ticked.includes(instance) &&
    !ticked.some((i) => i.agent === instance.agent && i.home === home);
  return (
    <small className="ob-more muted">
      和{" "}
      {instance.skills_with.map((path, at) => (
        <Fragment key={path}>
          {at > 0 && "、"}
          <PathText path={path} />
        </Fragment>
      ))}{" "}
      共用技能目录：给其中一份的技能，另一份也会读到。
      {alone && "只勾这一份时先不写进 agent，要把那一份也勾上。"}
    </small>
  );
}

/** What one configuration is used for: what is found in it is suggested for that. */
function Persona({
  name,
  view,
  onChange,
}: {
  name: string;
  view: SourceView;
  onChange: (persona: string) => void;
}) {
  if (view.shared)
    return (
      <small className="ob-more muted">
        {agentNames([view.agent])} 的所有配置都会读这里，只能放共用的内容。
      </small>
    );
  const set = view.persona ?? COMMON;
  return (
    <label className="ob-more ob-use">
      这份配置平时用来做什么
      <select
        value={set}
        aria-label={`${agentNames([view.agent])} ${name} 的用途`}
        onChange={(event) => onChange(event.target.value)}
      >
        {[...new Set([COMMON, "work", "personal", set])].map((id) => (
          <option key={id} value={id}>
            {id === COMMON ? "不分用途" : useName(id)}
          </option>
        ))}
      </select>
      {view.from === "layout" && <small>照现在的布局</small>}
      {view.from === "profile" && <small>按配置名猜的，不对就改</small>}
    </label>
  );
}

export function PickItems({
  progress,
  update,
  more,
}: {
  progress: Progress;
  update: Update;
  /** A later batch: the library has content, and new agents may have nothing new. */
  more?: boolean;
}) {
  const { instances } = useAgents();
  const { sync } = useShell();
  const sources = useMemo(
    () => sourcesOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.personas],
  );
  const vendors = useMemo(
    () => vendorsOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.vendors],
  );
  const found = useFresh(
    sources.length && sync
      ? JSON.stringify([sources, vendors, sync.head])
      : null,
    () => call<BatchPreview>("import.batch_preview", { sources, vendors }),
  );
  const items = found.data?.items ?? [];
  const pick = (item: Item) => pickOf(item, progress.picks[item.key]);
  const set = (item: Item, patch: Partial<Pick>) =>
    update((old) => ({
      picks: {
        ...old.picks,
        [item.key]: { ...old.picks[item.key], ...patch },
      },
    }));
  const differences = found.data?.differences ?? {};
  const problems = nameProblems(items, progress.picks, differences);
  const undecided = undecidedSecrets(items, progress.picks);
  const hasEncryptableUncertain = items.some((item) =>
    item.secrets.some((s) => s.uncertain && s.options.includes("encrypted")),
  );
  const encryptAllUncertain = () =>
    update((old) => {
      const next = { ...old.picks };
      for (const item of items) {
        const uncertain = item.secrets.filter(
          (s) => s.uncertain && s.options.includes("encrypted"),
        );
        if (!uncertain.length) continue;
        const current = pickOf(item, next[item.key]);
        next[item.key] = {
          ...next[item.key],
          secrets: {
            ...current.secrets,
            ...Object.fromEntries(
              uncertain.map((s) => [s.key, "encrypted" as const]),
            ),
          },
        };
      }
      return { picks: next };
    });
  const joining = more ? unbound(found.data?.sources ?? []) : [];
  const agents = [...new Set(instances.map((i) => i.agent))];
  const count = items.filter((item) => pick(item).on).length;
  const groups = (
    [
      ["attention", "要你决定的", "默认没有勾选。看过原因再决定要不要导入。"],
      ["common", "建议共用", ""],
      ["persona", "建议只给某一种用途", ""],
      ["one", "建议只给原来的 agent", "想让别的 agent 也用，可以改。"],
      ["local", "只留在这台电脑", "这些内容不会进知识库。"],
    ] as const
  )
    .map(([column, title, note]) => ({
      title,
      note,
      items: items.filter(
        (item) => groupOf(item) === column && !isExternal(item),
      ),
    }))
    .filter((group) => group.items.length > 0);

  return (
    <Needs methods={["local.scan", "import.batch_preview"]}>
      <FoundAgents
        progress={progress}
        update={update}
        found={found.loading ? undefined : found.data}
        onReload={found.reload}
        more={more}
      />

      {found.error ? (
        <ErrorNotice error={found.error} retry={found.reload} />
      ) : found.loading && !found.data ? (
        <p role="status">正在读取内容…</p>
      ) : (
        found.data && (
          <>
            {items.length > 0 && (
              <p className="inset">
                <span>
                  默认都是明文，存进你的私有仓。不想让仓库里出现原文的，现在就勾「整份加密」。
                </span>
                <strong>
                  以后再加密也可以，但之前的历史里仍然有明文，去不掉。
                </strong>
              </p>
            )}
            {!items.length && <p role="status">没有新的内容可以导入。</p>}
            {hasEncryptableUncertain && (
              <div className="inset">
                <p>
                  有些连接带有认不出来的字段，不加密会明文进库。请逐项选加密或照旧明文，也可以一次全选加密。
                </p>
                <div className="actions">
                  <button type="button" onClick={encryptAllUncertain}>
                    认不出来的字段全部选加密
                  </button>
                </div>
              </div>
            )}
            {groups.map((group) => (
              <section key={group.title} aria-label={group.title}>
                <h3>
                  {group.title} <small>{group.items.length} 项</small>
                </h3>
                {group.note && <p className="muted">{group.note}</p>}
                <ul className="ob-items">
                  {group.items.map((item) => (
                    <Row
                      key={item.key}
                      item={item}
                      pick={pick(item)}
                      agents={agents}
                      update={update}
                      problem={problems[item.key]}
                      missingSecrets={undecided[item.key]}
                      both={differences[item.key]}
                      vendor={found.data?.vendors.find((v) => v.id === item.id)}
                      set={(patch) => set(item, patch)}
                    />
                  ))}
                </ul>
              </section>
            ))}
            <Vendors
              items={items}
              views={found.data.vendors}
              grants={progress.vendors}
              busy={found.loading}
              update={update}
              reload={found.reload}
            />
            {more && (
              <Held
                items={found.data.existing ?? []}
                written={found.data.skipped
                  .filter((s) => s.reason === "managed")
                  .map((s) => s.path)}
              />
            )}
            <Skipped
              skipped={found.data.skipped.filter(
                (s) => !(more && ["existing", "managed"].includes(s.reason)),
              )}
            />
          </>
        )
      )}
      <div className="actions">
        <span className="muted" role="status">
          已勾选 {count} 项
        </span>
        {more && !count && !joining.length ? (
          // Also the way on after the import was confirmed in a terminal.
          <button
            type="button"
            className="primary"
            disabled={found.loading || !found.data}
            onClick={() => update({ imported: true })}
          >
            这次不加，看写进 agent 还差什么
          </button>
        ) : (
          <button
            type="button"
            className="primary"
            disabled={
              !(count || joining.length) ||
              Object.keys(problems).length > 0 ||
              Object.keys(undecided).length > 0 ||
              found.loading
            }
            onClick={() => update({ reviewing: true })}
          >
            {!count && joining.length
              ? "不导入内容，只接上新的 agent"
              : "核对要导入的内容"}
          </button>
        )}
      </div>
    </Needs>
  );
}

const groupOf = ({
  column: { column },
  suggestion,
  unreadable,
  grant_warning,
}: Item) =>
  unreadable || (grant_warning && column !== "local")
    ? "attention"
    : column === "common" && suggestion?.basis === "one_agent"
      ? "one"
      : column;
const DESTINATIONS: Record<Destination, string> = {
  encrypted: "加密后同步到其他电脑",
  plain: "照旧明文（会明文进库）",
  local_only: "只留在这台电脑",
  discard: "不要，导入后自己重填",
};

function Row({
  item,
  pick,
  agents,
  problem,
  missingSecrets,
  both,
  vendor: found,
  set,
  update,
}: {
  item: Item;
  pick: Pick;
  agents: string[];
  problem?: string;
  missingSecrets?: string[];
  both?: Difference[];
  /** What was found where the person said this third-party skill lies. */
  vendor?: VendorView;
  set: (patch: Partial<Pick>) => void;
  update: Update;
}) {
  const effects = effectNames(item.effects);
  const detectedSecrets = item.secrets.filter((s) => !s.uncertain);
  const uncertainSecrets = item.secrets.filter((s) => s.uncertain);
  const remaining = uncertainSecrets.filter(
    (s) => s.options.includes("plain") && !pick.secrets?.[s.key],
  );
  // What needs a decision is often the name; do not hide it.
  const [open, setOpen] = useState(item.column.column === "attention");
  const vendor = item.sources.some((s) => s.origin === "vendor");
  const sets = [
    ...new Set([
      COMMON,
      "work",
      "personal",
      item.suggestion?.set ?? COMMON,
      pick.set,
    ]),
  ];
  const only = pick.only ?? [];
  const why = suggestionText(item);
  // Every profile of an agent may read the same file; it is one place.
  const places = item.sources.filter(
    ({ source: { path, locator } }, index, all) =>
      all.findIndex(
        ({ source }) =>
          source.path === path &&
          (source.locator ?? null) === (locator ?? null),
      ) === index,
  );
  return (
    <li>
      <label className="ob-check">
        <input
          type="checkbox"
          checked={pick.on}
          disabled={!item.selectable || (!!item.quote && !pick.on)}
          onChange={() =>
            set({
              on: !pick.on,
              ...(item.quote && { quote_description: !pick.on }),
            })
          }
        />
        <span>
          <strong>{item.id}</strong>
          <span className="ob-tags">
            <span className="tag">{KINDS[item.kind]}</span>
            {places.length > 1 && (item.pins?.length ?? 0) < 2 && (
              <span className="tag done">
                {places.length} 处内容相同，合成一份
              </span>
            )}
            {detectedSecrets.length > 0 && (
              <span className="tag warn">
                含 {plural(detectedSecrets.length, "个密钥")}
              </span>
            )}
            {uncertainSecrets.length > 0 && (
              <span className="tag warn">
                {plural(uncertainSecrets.length, "项认不出来的字段")}
              </span>
            )}
            {effects.map((name) => (
              <span key={name} className="tag warn">
                {name}
              </span>
            ))}
          </span>
        </span>
      </label>
      <div className="ob-more">
        {item.unreadable && (
          <p className="warn-text">
            {item.unreadable}。{!pick.on && "只有它先不导入，不影响其他的。"}
          </p>
        )}
        {item.column.reason && (!item.unreadable || item.quote) && (
          <p className="warn-text">
            <Said text={item.column.reason} />
          </p>
        )}
        {item.quote && (
          <>
            <label className="ob-check">
              <input
                type="checkbox"
                aria-label={`给 ${item.id} 的说明加上引号再导入`}
                checked={pick.on}
                onChange={() =>
                  set({ on: !pick.on, quote_description: !pick.on })
                }
              />
              <span>
                给说明加上引号再导入
                <small>
                  只改存进知识库的那份，agent 里的原文件不动。改的是第{" "}
                  {item.quote.line} 行：
                </small>
              </span>
            </label>
            <Quoted item={item} />
          </>
        )}
        {both && <Both id={item.id} items={both} />}
        <VendorSource item={item} view={found} update={update} />
        {uncertainSecrets.length > 0 && (
          <p className="warn-text">
            认不出来的字段（不加密会明文进库）：
            {uncertainSecrets.map((s) => s.field).join("、")}
          </p>
        )}
        {why && <p className="muted">{why}</p>}
        {item.grant_warning && (
          <p className="warn-text">
            接管以后会用不了：
            <Said text={item.grant_warning} />
          </p>
        )}
        {item.warnings
          .filter((warning) => warning !== item.grant_warning)
          .map((warning, index) => (
            <p key={index} className="warn-text">
              <Said text={warning} />
            </p>
          ))}
        <ul className="ob-sources" aria-label={`${item.id} 的来源`}>
          {places.map((s, index) => (
            <li key={index}>
              <small>
                来自 {agentName(s.agent)}
                {s.profile && ` · ${s.profile}`}{" "}
                <PathText path={s.source.path} />
              </small>
            </li>
          ))}
        </ul>
        {pick.on && (
          <>
            <details
              open={open || !!problem}
              onToggle={(event) => setOpen(event.currentTarget.open)}
            >
              <summary>
                改名字、给谁用
                {`（${[
                  pick.id !== item.id && pick.id,
                  setName(pick.set),
                  only.length ? `只给 ${agentNames(only)}` : "所有 agent",
                ]
                  .filter(Boolean)
                  .join("，")}）`}
              </summary>
              <div className="ob-pair">
                <label className="ob-field">
                  名字
                  <input
                    value={pick.id}
                    disabled={vendor}
                    spellCheck={false}
                    aria-label={`${item.id} 的名字`}
                    aria-invalid={!!problem}
                    onChange={(event) => set({ id: event.target.value })}
                  />
                  {problem && <small className="warn-text">{problem}</small>}
                  {vendor && <small>第三方技能不能改名</small>}
                </label>
                <label className="ob-field">
                  给谁用
                  <select
                    value={pick.set}
                    aria-label={`${item.id} 给谁用`}
                    onChange={(event) => set({ set: event.target.value })}
                  >
                    {sets.map((id) => (
                      <option key={id} value={id}>
                        {setName(id)}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
              <Only
                item={item}
                only={only}
                agents={agents}
                onChange={(only) => set({ only })}
              />
            </details>
            {encryptable(item) && (
              <label className="ob-check">
                <input
                  type="checkbox"
                  aria-label={`整份加密 ${item.id}`}
                  checked={!!pick.encrypt}
                  onChange={() => set({ encrypt: !pick.encrypt })}
                />
                <span>
                  整份加密
                  {pick.encrypt && <small>{item.encryption_prompt}</small>}
                </span>
              </label>
            )}
            {uncertainSecrets.some((s) => s.options.includes("encrypted")) && (
              <div className="actions">
                <button
                  type="button"
                  aria-label={`把 ${item.id} 认不出来的字段全部选加密`}
                  onClick={() =>
                    set({
                      secrets: {
                        ...pick.secrets,
                        ...Object.fromEntries(
                          uncertainSecrets
                            .filter((s) => s.options.includes("encrypted"))
                            .map((s) => [s.key, "encrypted" as const]),
                        ),
                      },
                    })
                  }
                >
                  全部选加密
                </button>
              </div>
            )}
            {remaining.length > 0 && (
              <div className="actions">
                <button
                  type="button"
                  aria-label={`${item.id} 这一条剩下的都不是密钥`}
                  onClick={() =>
                    set({
                      secrets: {
                        ...pick.secrets,
                        ...Object.fromEntries(
                          remaining.map((s) => [s.key, "plain" as const]),
                        ),
                      },
                    })
                  }
                >
                  这一条剩下的都不是密钥
                </button>
              </div>
            )}
            {missingSecrets && missingSecrets.length > 0 && (
              <p className="warn-text">
                请先决定是否加密（未选择不能导入）：{missingSecrets.join("、")}
              </p>
            )}
            {item.secrets.map((secret) => (
              <label key={secret.key} className="ob-field">
                <span>
                  {secret.uncertain ? "认不出来的字段" : "密钥"}{" "}
                  <code>{secret.field}</code>
                </span>
                {secret.uncertain && (
                  <small>
                    {secret.notice ?? "认不出是不是密钥；不加密的话会明文进库"}
                  </small>
                )}
                <select
                  aria-label={
                    secret.uncertain
                      ? `${item.id} 的字段 ${secret.field}`
                      : `${item.id} 的密钥 ${secret.field}`
                  }
                  value={
                    pick.secrets?.[secret.key] ??
                    (secret.uncertain ? "" : "encrypted")
                  }
                  onChange={(event) =>
                    set({
                      secrets: {
                        ...pick.secrets,
                        [secret.key]: event.target.value as Destination,
                      },
                    })
                  }
                >
                  {secret.uncertain && !pick.secrets?.[secret.key] && (
                    <option value="">
                      {secret.options.includes("encrypted")
                        ? "请选择（加密或明文）"
                        : "请选择（确认非密钥再选明文）"}
                    </option>
                  )}
                  {secret.options.map((option) => (
                    <option key={option} value={option}>
                      {DESTINATIONS[option] ?? option}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </>
        )}
      </div>
    </li>
  );
}

/** The one line that changes, before and after. */
export function Quoted({ item: { id, quote } }: { item: Item }) {
  if (!quote?.before || !quote.after) return null;
  return (
    <div className="ob-sides" role="group" aria-label={`${id} 改前改后`}>
      <Side title="改前" text={visible(quote.before)} />
      <Side title="改后" text={visible(quote.after)} />
    </div>
  );
}

/** Which agents get it. Naming them keeps it from every agent added later. */
function Only({
  item,
  only,
  agents,
  onChange,
}: {
  item: Item;
  only: string[];
  agents: string[];
  onChange: (only: string[]) => void;
}) {
  const own = [...new Set(item.sources.map((s) => s.agent))];
  return (
    <fieldset className="ob-choices" aria-label={`${item.id} 给哪些 agent`}>
      <label className="ob-check">
        <input
          type="checkbox"
          checked={!only.length}
          onChange={() => onChange(only.length ? [] : own)}
        />
        <span>所有 agent，以后新接入的也算</span>
      </label>
      {only.length > 0 &&
        [...new Set([...agents, ...only])].map((agent) => {
          const on = only.includes(agent);
          return (
            <label key={agent} className="ob-check ob-more">
              <input
                type="checkbox"
                checked={on}
                // The last one stays: none at all would mean every agent.
                disabled={on && only.length === 1}
                onChange={() =>
                  onChange(
                    on ? only.filter((a) => a !== agent) : [...only, agent],
                  )
                }
              />
              <span>{agentNames([agent])}</span>
            </label>
          );
        })}
    </fieldset>
  );
}

function Skipped({ skipped }: { skipped: BatchPreview["skipped"] }) {
  if (!skipped.length) return null;
  const reasons = [...new Set(skipped.map((s) => s.reason))];
  return (
    <details>
      <summary>跳过了 {skipped.length} 处，看原因</summary>
      <ul className="ob-list">
        {reasons.map((reason) => (
          <li key={reason}>
            {SKIPS[reason] ?? "没有导入"}
            {skipped
              .filter((s) => s.reason === reason)
              .map((s, index) => (
                <div key={index}>
                  <PathText path={s.path} />
                </div>
              ))}
          </li>
        ))}
      </ul>
    </details>
  );
}
