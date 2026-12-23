import { useMemo, useState } from "react";
import {
  AgentLabel,
  agentName,
  call,
  ErrorNotice,
  Reload,
  useAgents,
  useShell,
  type Instance,
} from "../common";
import { effectNames, encryptable, KINDS, plural, SKIPS } from "./labels";
import type { Pick, Progress, Update } from "./progress";
import { Needs, useFresh } from "./steps";
import type { BatchPreview, Destination, Item } from "./types";
import { isId } from "./validate";

export const sourceKey = (i: Instance) =>
  `${i.agent}#${i.home}#${i.native_profile ?? ""}`;
export const sourcesOf = (instances: Instance[], excluded: string[]) =>
  instances
    .filter((i) => !excluded.includes(sourceKey(i)))
    .map((i) => ({
      agent: i.agent,
      root: i.home,
      ...(i.native_profile && { native_profile: i.native_profile }),
    }));

/** The service's proposal; what it marks for attention waits for the person. */
export function pickOf(item: Item, saved: Pick | undefined): Pick {
  if (saved) return { ...saved, on: saved.on && item.selectable };
  const { column, set } = item.column;
  return {
    on: item.selectable && (column === "common" || column === "persona"),
    id: item.id,
    set: set ?? "common",
    encrypt: false,
    secrets: Object.fromEntries(
      item.secrets.map((s) => [s.key, "encrypted" as const]),
    ),
  };
}

/** What `import.batch_preview` and `import.batch_commit` take, from the ticked items. */
export function choicesOf(items: Item[], picks: Record<string, Pick>) {
  return Object.fromEntries(
    items
      .map((item) => [item, pickOf(item, picks[item.key])] as const)
      .filter(([, pick]) => pick.on)
      .map(([item, { id, set, encrypt, secrets }]) => [
        item.key,
        {
          id,
          set,
          ...(encryptable(item) && encrypt && { encrypt }),
          ...(item.secrets.length > 0 && { secrets }),
        },
      ]),
  );
}

/** Why the ticked names cannot be used, by item. */
export function nameProblems(items: Item[], picks: Record<string, Pick>) {
  const seen = new Map<string, string>();
  const problems: Record<string, string> = {};
  for (const item of items) {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) continue;
    const name = `${item.kind}/${pick.id}`;
    if (!isId(pick.id))
      problems[item.key] =
        "只能用小写字母、数字和短横线，以字母开头，最多 64 个字。";
    else if (seen.has(name))
      problems[item.key] = problems[seen.get(name)!] = "和另一项重名了。";
    seen.set(name, item.key);
  }
  return problems;
}

/** The agents found on this machine, and which of them to take content from. */
export function FoundAgents({
  progress,
  update,
  onReload,
}: {
  progress: Progress;
  update: Update;
  onReload?: () => void;
}) {
  const { instances, loading, scanError, reload } = useAgents();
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
            const on = !progress.excluded.includes(key);
            return (
              <li key={key}>
                <label className="ob-check">
                  <input
                    type="checkbox"
                    checked={on}
                    onChange={() =>
                      update({
                        excluded: on
                          ? [...progress.excluded, key]
                          : progress.excluded.filter((k) => k !== key),
                      })
                    }
                  />
                  <span>
                    <AgentLabel
                      agent={instance.agent}
                      landing={instance.native_profile}
                    />
                    <small>
                      <code>{instance.home}</code>
                    </small>
                    {instance.read_only && (
                      <span className="tag warn">
                        {instance.version
                          ? "这个版本只能导入，不能写入"
                          : instance.no_answer
                            ? "这次没有问到版本，重新查找一次就好"
                            : "认不出版本，只能导入，不能写入"}
                      </span>
                    )}
                  </span>
                </label>
              </li>
            );
          })}
        </ul>
      ) : (
        <p role="status" className="muted">
          {loading ? "正在查找…" : "没有找到能导入的 agent 配置。"}
        </p>
      )}
    </section>
  );
}

export function PickItems({
  progress,
  update,
}: {
  progress: Progress;
  update: Update;
}) {
  const { instances } = useAgents();
  const { sync } = useShell();
  const sources = useMemo(
    () => sourcesOf(instances, progress.excluded),
    [instances, progress.excluded],
  );
  const found = useFresh(
    sources.length && sync ? JSON.stringify([sources, sync.head]) : null,
    () => call<BatchPreview>("import.batch_preview", { sources }),
  );
  const items = found.data?.items ?? [];
  const pick = (item: Item) => pickOf(item, progress.picks[item.key]);
  const set = (item: Item, patch: Partial<Pick>) =>
    update((old) => ({
      picks: {
        ...old.picks,
        [item.key]: { ...pickOf(item, old.picks[item.key]), ...patch },
      },
    }));
  const problems = nameProblems(items, progress.picks);
  const count = items.filter((item) => pick(item).on).length;
  const groups = (
    [
      ["attention", "要你决定的", "默认没有勾选。看过原因再决定要不要导入。"],
      ["common", "所有 agent 共用", ""],
      ["persona", "只给某一种用途", ""],
      ["local", "只留在这台电脑", "这些内容不会进知识库。"],
    ] as const
  )
    .map(([column, title, note]) => ({
      title,
      note,
      items: items.filter((item) => item.column.column === column),
    }))
    .filter((group) => group.items.length > 0);

  return (
    <Needs methods={["local.scan", "import.batch_preview"]}>
      <FoundAgents
        progress={progress}
        update={update}
        onReload={found.reload}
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
                      problem={problems[item.key]}
                      set={(patch) => set(item, patch)}
                    />
                  ))}
                </ul>
              </section>
            ))}
            <Skipped skipped={found.data.skipped} />
          </>
        )
      )}
      <div className="actions">
        <span className="muted" role="status">
          已勾选 {count} 项
        </span>
        <button
          type="button"
          className="primary"
          disabled={!count || Object.keys(problems).length > 0 || found.loading}
          onClick={() => update({ reviewing: true })}
        >
          核对要导入的内容
        </button>
      </div>
    </Needs>
  );
}

const SETS: Record<string, string> = {
  common: "所有 agent 共用",
  work: "只给工作用",
  personal: "只给个人用",
};
const DESTINATIONS: Record<Destination, string> = {
  encrypted: "加密后同步到其他电脑",
  local_only: "只留在这台电脑",
  discard: "不要，导入后自己重填",
};

function Row({
  item,
  pick,
  problem,
  set,
}: {
  item: Item;
  pick: Pick;
  problem?: string;
  set: (patch: Partial<Pick>) => void;
}) {
  const effects = effectNames(item.effects);
  // What needs a decision is often the name; do not hide it.
  const [open, setOpen] = useState(item.column.column === "attention");
  const vendor = item.sources.some((s) => s.origin === "vendor");
  const sets = [
    ...new Set([...Object.keys(SETS), item.column.set ?? "common", pick.set]),
  ];
  return (
    <li>
      <label className="ob-check">
        <input
          type="checkbox"
          checked={pick.on}
          disabled={!item.selectable}
          onChange={() => set({ on: !pick.on })}
        />
        <span>
          <strong>{item.id}</strong>
          <span className="ob-tags">
            <span className="tag">{KINDS[item.kind]}</span>
            {item.sources.length > 1 && (
              <span className="tag done">
                {item.sources.length} 处内容相同，合成一份
              </span>
            )}
            {item.secrets.length > 0 && (
              <span className="tag warn">
                含 {plural(item.secrets.length, "个密钥")}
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
        {item.column.reason && (
          <p className="warn-text">{item.column.reason}</p>
        )}
        {item.warnings.map((warning, index) => (
          <p key={index} className="warn-text">
            {warning}
          </p>
        ))}
        <ul className="ob-sources" aria-label={`${item.id} 的来源`}>
          {item.sources.map((s, index) => (
            <li key={index}>
              <small>
                来自 {agentName(s.agent)}
                {s.profile && ` · ${s.profile}`}
                <code> {s.source.path}</code>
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
                {(pick.id !== item.id || pick.set !== "common") &&
                  `（${pick.id}，${SETS[pick.set] ?? pick.set}）`}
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
                        {SETS[id] ?? id}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
              {pick.set !== "common" && (
                <p className="muted">
                  还要在布局里指定哪个 agent 用这一组，它才会装进去。
                </p>
              )}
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
            {item.secrets.map((secret) => (
              <label key={secret.key} className="ob-field">
                <span>
                  密钥 <code>{secret.field}</code>
                </span>
                <select
                  aria-label={`${item.id} 的密钥 ${secret.field}`}
                  value={pick.secrets?.[secret.key] ?? "encrypted"}
                  onChange={(event) =>
                    set({
                      secrets: {
                        ...pick.secrets,
                        [secret.key]: event.target.value as Destination,
                      },
                    })
                  }
                >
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
                <code key={index}>{s.path}</code>
              ))}
          </li>
        ))}
      </ul>
    </details>
  );
}
