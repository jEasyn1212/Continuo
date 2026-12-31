import { useMemo, useRef } from "react";
import {
  call,
  ErrorNotice,
  outcomeUnknown,
  place,
  ServiceError,
  useAgents,
  useLocalAction,
  useShell,
} from "../common";
import { ConnectRemote } from "./ConnectRemote";
import {
  agentNames,
  COMMON,
  KINDS,
  landingName,
  setName,
  useName,
} from "../pages/start/labels";
import { Quoted } from "./PickItems";
import {
  answered,
  choicesOf,
  included,
  sourceKey,
  sourcesOf,
  unbound,
  vendorsOf,
  viewName,
} from "../pages/start/picks";
import type { Pick, Progress, Update } from "../pages/start/progress";
import { RecoveryKey } from "./RecoveryKey";
import { Ended, Needs } from "./steps";
import { useChange, useFresh } from "../pages/start/turns";
import type {
  BatchPreview,
  BatchResult,
  Choice,
  DeviceList,
  Item,
  LayoutConflict,
} from "../pages/start/types";

const wants = (choice: Choice, where: string) =>
  Object.values(choice.secrets ?? {}).some((d) => d === where);

/** The exact list, what has to be ready first, and the one confirmation that imports it. */
export function ReviewImport({
  progress,
  update,
  more,
}: {
  progress: Progress;
  update: Update;
  /** A later batch, which may also only connect new agents. */
  more?: boolean;
}) {
  const { instances, loading } = useAgents();
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const before = useRef<string | null>(null);
  const sources = useMemo(
    () => sourcesOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.personas],
  );
  const vendors = useMemo(
    () => vendorsOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.vendors],
  );
  const devices = useFresh(
    sync ? `devices@${sync.head}@${sync.remote}` : null,
    () => call<DeviceList>("device.list"),
  );
  // The first answer tells which of the saved choices still exist; the second is the plan.
  const library = sync && `${sync.head}@${sync.remote}`;
  const plan = useFresh(
    sources.length && library
      ? JSON.stringify([
          sources,
          vendors,
          progress.picks,
          library,
          !!devices.data?.recipients,
        ])
      : null,
    async () => {
      const found = await call<BatchPreview>("import.batch_preview", {
        sources,
        vendors,
      });
      const choices = choicesOf(found.items, progress.picks);
      const none = !Object.keys(choices).length;
      if (none && !(more && unbound(found.sources).length))
        return { choices, preview: null };
      const preview = await call<BatchPreview>("import.batch_preview", {
        sources,
        vendors,
        choices,
        ...(none && { connect: true }),
      });
      return { choices, preview: preview.changes.length ? preview : null };
    },
  );
  const back = () => update({ reviewing: false });
  const backButton = (
    <button type="button" onClick={back} disabled={change.busy}>
      改选择
    </button>
  );
  if (plan.error)
    return (
      <>
        <ErrorNotice error={plan.error} retry={plan.reload} />
        <div className="actions">{backButton}</div>
      </>
    );
  if (!plan.data)
    return (
      <p role="status">
        {loading || plan.loading
          ? "正在按你的选择生成清单…"
          : "没有找到能导入的 agent 配置。"}
      </p>
    );
  const { choices, preview } = plan.data;
  if (!preview)
    return (
      <>
        <Ended
          change={change}
          now={
            before.current && before.current !== sync?.head
              ? "知识库的内容已经更新，刚才勾选的都已在库里，不用再导一次。"
              : "没有勾选要导入的内容。"
          }
        />
        <p role="status">现在没有要导入的：没有勾选，或者勾选的已经在库里。</p>
        <div className="actions">
          {backButton}
          <button
            type="button"
            className="primary"
            onClick={() => update({ imported: true, reviewing: false })}
          >
            继续下一步
          </button>
        </div>
      </>
    );

  const joining = more ? unbound(preview.sources) : [];
  const picked = preview.items.filter((item) => choices[item.key]);
  const encrypted = picked.filter((item) => choices[item.key].encrypt);
  const synced = picked.filter((item) => wants(choices[item.key], "encrypted"));
  const local = picked.filter((item) => wants(choices[item.key], "local_only"));
  const names = (items: typeof picked) =>
    items.map((item) => choices[item.key].id).join("、");
  // Without a private repository only text, skills and connections without a secret can be
  // imported. Should the service refuse those too, that is for it to say when it is asked.
  const waiting = sync?.remote
    ? []
    : [
        { why: "密钥要加密后同步到其他电脑", items: synced },
        { why: "密钥只留在这台电脑", items: local },
        { why: "要整份加密", items: encrypted },
      ].filter((group) => group.items.length > 0);
  const patch = (item: Item, change: Partial<Pick>) =>
    update((old) => ({
      picks: {
        ...old.picks,
        [item.key]: { ...old.picks[item.key], ...change },
      },
    }));
  const refused =
    change.end === "failed" &&
    change.error instanceof ServiceError &&
    ["blocked", "push_rejected"].includes(change.error.code);
  const cipher = encrypted.length + synced.length > 0;
  const needRemote = waiting.length > 0 || (!sync?.remote && refused);
  const needKey =
    devices.data?.recipients === null &&
    (cipher || (refused && local.length > 0));

  const { landings, conflicts, filled } = preview.layout;
  const landingNames = new Map(
    landings.map((l) => [l.id, landingName(l, landings)]),
  );
  const placeNames = (ids: string[]) =>
    ids.map((id) => landingNames.get(id) ?? id).join("、");
  const targets = new Map(preview.reach.map((r) => [r.key, r.targets]));
  /** Reads the configuration the way the layout already has it. */
  function follow(conflict: LayoutConflict) {
    const at = preview!.sources.findIndex(
      (s) =>
        s.agent === conflict.agent &&
        s.root === conflict.home &&
        s.native_profile === conflict.native_profile,
    );
    const instance = answered(instances, progress, preview!)[at];
    if (instance)
      update((old) => ({
        personas: {
          ...old.personas,
          [sourceKey(instance)]:
            (conflict.kind === "other_set" && conflict.bound) || COMMON,
        },
      }));
  }

  async function commit() {
    before.current = sync?.head ?? null;
    const outcome = await change.go(
      () =>
        run<BatchResult>("import.batch_commit", {
          sources,
          vendors,
          choices,
          ...(!picked.length && { connect: true }),
          preview: preview!.digest,
        }),
      (result) =>
        update({
          imported: true,
          reviewing: false,
          picks: {},
          incomplete: result.incomplete,
        }),
    );
    if (
      outcome.status === "failed" &&
      outcome.error instanceof ServiceError &&
      outcome.error.details.published
    )
      update({ imported: true, reviewing: false, picks: {} });
  }

  return (
    <Needs methods={["import.batch_commit"]}>
      {!picked.length && <p>这次不导入内容。</p>}
      <ul className="ob-list" aria-label="将要导入">
        {picked.map((item) => {
          const choice = choices[item.key];
          const plainFields = item.secrets
            .filter((s) => s.uncertain && choice.secrets?.[s.key] === "plain")
            .map((s) => s.field);
          const hasSecretRoute =
            wants(choice, "encrypted") ||
            wants(choice, "local_only") ||
            wants(choice, "discard");
          return (
            <li key={item.key}>
              <strong>{choice.id}</strong>
              <small>
                {" "}
                {item.pins?.length ? "第三方" : ""}
                {KINDS[item.kind]}
                {choice.set !== COMMON && ` · ${setName(choice.set)}`}
                {choice.only && ` · 只给 ${agentNames(choice.only)}`}
                {choice.encrypt && " · 整份加密"}
                {item.secrets.length > 0 &&
                  hasSecretRoute &&
                  ` · 密钥${
                    wants(choice, "encrypted")
                      ? "加密后同步"
                      : wants(choice, "local_only")
                        ? "只留本机"
                        : "不导入"
                  }`}
              </small>
              {plainFields.length > 0 && (
                <small className="ob-reach warn-text">
                  会明文进库：{plainFields.join("、")}
                </small>
              )}
              {targets.get(item.key)?.length ? (
                <small className="ob-reach">
                  会装到 {placeNames(targets.get(item.key)!)}
                </small>
              ) : (
                <small className="ob-reach warn-text">
                  这台电脑上哪儿都装不到，只会存进知识库。
                </small>
              )}
              {choice.quote_description && (
                <>
                  <small className="ob-reach">
                    说明会加上引号（第 {item.quote?.line}{" "}
                    行），只改知识库里的那份：
                  </small>
                  <Quoted item={item} />
                </>
              )}
            </li>
          );
        })}
      </ul>
      {joining.length > 0 && (
        <p>
          布局里会接上：{joining.map(viewName).join("、")}
          。原来的落点和分组都不动。
        </p>
      )}
      <p>
        会在知识库里新增或更新 {preview.changes.length} 个文件
        {preview.layout.selects &&
          `，并让本机使用布局「${preview.layout.layout}」（${placeNames(preview.layout.targets)}）`}
        。agent 原来的文件一个字都不改。
      </p>
      {filled.length > 0 && (
        <p>布局里原来没写用途的，会补上：{placeNames(filled)}。</p>
      )}
      <details>
        <summary>看是哪些文件</summary>
        {preview.changes.map((c) => (
          <code key={c.path}>{c.path}</code>
        ))}
      </details>
      {preview.incomplete.length > 0 && (
        <p className="warn-text">
          这些第三方技能取不全，不会导入：{preview.incomplete.join("、")}。
        </p>
      )}

      <Ended
        change={change}
        now={
          before.current && before.current !== sync?.head
            ? outcomeUnknown(change.error)
              ? "知识库的内容已经更新，刚才很可能导入成功了。已经在库里的不会再列出来；同名的会标成「要你决定」，不要重复勾选。"
              : "知识库的内容有更新，清单已经重新读取。"
            : outcomeUnknown(change.error)
              ? "还看不出这一批有没有进库，agent 的文件没有动。先到同步页同步一次，再看要不要重做。"
              : "这些内容还没有导入，agent 的文件没有动。"
        }
      />

      {conflicts.length > 0 ? (
        <section className="inset" aria-label="和现在的布局对不上">
          <h3>和现在的布局对不上</h3>
          <p>布局里已经写好的不会被覆盖。先定下来用哪个，再导入。</p>
          <ul className="ob-list">
            {conflicts.map((c) => (
              <li key={`${c.agent} ${c.home} ${c.native_profile}`}>
                <strong>
                  {agentNames([c.agent])}
                  {c.native_profile && ` · ${c.native_profile}`}
                </strong>
                <code> {place(c.home)}</code>
                <p>
                  {c.kind === "shared_root"
                    ? `它的所有配置都会读这里，不能只给${useName(c.wanted ?? "")}用。`
                    : `布局里是${c.bound ? setName(c.bound) : "不分用途"}，这次选的是${c.wanted ? setName(c.wanted) : "不分用途"}。`}
                </p>
                <button
                  type="button"
                  aria-label={`${place(c.home)} ${c.kind === "shared_root" ? "改成不分用途" : "照现在的布局"}`}
                  disabled={change.busy || plan.loading}
                  onClick={() => follow(c)}
                >
                  {c.kind === "shared_root" ? "改成不分用途" : "照现在的布局"}
                </button>
              </li>
            ))}
          </ul>
          <p className="muted">想换用途，先到知识库里改布局，再回来导入。</p>
        </section>
      ) : needRemote ? (
        <section className="inset" aria-label="没连私有仓">
          {!waiting.length && <h3>先连上私有仓</h3>}
          {waiting.length > 0 ? (
            <>
              <h3>有内容现在还不能导入</h3>
              <p>
                没连私有仓时，文字、技能和不带密钥的连接可以导入，只存在这台电脑上。下面这些还不能：
              </p>
              {waiting.map(({ why, items }) => (
                <section key={why} aria-label={why}>
                  <h4>{why}</h4>
                  <ul className="ob-list">
                    {items.map((item) => (
                      <li key={item.key}>
                        <strong>{choices[item.key].id}</strong>
                        <div className="actions">
                          {item.secrets.length > 0 &&
                            item.secrets.every((s) =>
                              s.options.includes("discard"),
                            ) && (
                              <button
                                type="button"
                                aria-label={`导入 ${choices[item.key].id}，不要密钥`}
                                disabled={change.busy || plan.loading}
                                onClick={() =>
                                  patch(item, {
                                    secrets: Object.fromEntries(
                                      item.secrets.map((s) => [
                                        s.key,
                                        "discard" as const,
                                      ]),
                                    ),
                                  })
                                }
                              >
                                不要密钥
                              </button>
                            )}
                          <button
                            type="button"
                            aria-label={`这次不导入 ${choices[item.key].id}`}
                            disabled={change.busy || plan.loading}
                            onClick={() => patch(item, { on: false })}
                          >
                            这次不导入
                          </button>
                        </div>
                      </li>
                    ))}
                  </ul>
                </section>
              ))}
              <p className="muted">
                「这次不导入」会让它留在原来的配置里。「不要密钥」只导入其余部分，密钥以后自己重填。
              </p>
              <h4>想原样导入，先连上私有仓</h4>
            </>
          ) : (
            <p>刚才因为还没有私有仓，导入被挡住了。连上以后再导入。</p>
          )}
          <ConnectRemote progress={progress} update={update} />
        </section>
      ) : needKey ? (
        <section className="inset" aria-label="先创建恢复口令">
          <h3>先创建恢复口令</h3>
          <p>
            {names([...new Set([...encrypted, ...synced, ...local])])}{" "}
            要用到加密。换电脑时，靠这个口令把它们取回来；口令丢了，加密的内容就找不回来。
          </p>
          <RecoveryKey first now="还没有恢复口令，内容也还没有导入。" />
        </section>
      ) : (
        <div className="actions">
          {backButton}
          <button
            type="button"
            className="primary"
            disabled={plan.loading || devices.loading || change.busy}
            onClick={() => void commit()}
          >
            {picked.length
              ? `导入这 ${picked.length} 项`
              : "只接上，不导入内容"}
          </button>
        </div>
      )}
      {(needRemote || needKey || conflicts.length > 0) && (
        <div className="actions">{backButton}</div>
      )}
    </Needs>
  );
}
