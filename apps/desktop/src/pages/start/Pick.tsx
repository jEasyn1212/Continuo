import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  call,
  ErrorNotice,
  oneLine,
  outcomeUnknown,
  PathText,
  ServiceError,
  useAgents,
  useLocalAction,
  useShell,
} from "../../common";
import { Bones, Button, Fold, Reused, TextButton } from "../../design";
import { COMMON, landingName, SKIPS } from "../../onboarding/labels";
import {
  choicesOf,
  nameProblems,
  pickOf,
  sourcesOf,
  unbound,
  undecidedSecrets,
  vendorsOf,
  viewName,
} from "../../onboarding/PickItems";
import type {
  Pick as Picked,
  Progress,
  Update,
} from "../../onboarding/progress";
import { useChange, useFresh, useKept } from "../../onboarding/steps";
import type {
  BatchPreview,
  BatchResult,
  Choice,
  DeviceList,
  Item,
  LayoutConflict,
} from "../../onboarding/types";
import { about, Configs } from "./Configs";
import { useConnect } from "./Connect";
import { Held } from "./Held";
import { Items } from "./Items";
import {
  doubtsOf,
  foundOf,
  keptOf,
  plainOf,
  sendAll,
  startPicks,
} from "./model";
import { apart, type Group } from "./apart";
import { Body, Now, saidOf, show, useMissing } from "./parts";
import {
  Doubts,
  NeedsRemote,
  Passphrase,
  Secrets,
  usePassphrase,
} from "./Secrets";

const wants = (choice: Choice | undefined, where: string) =>
  Object.values(choice?.secrets ?? {}).some((d) => d === where);
/** 连着点几下，只在停下来以后问一次。 */
function useSettledKey(key: string | null) {
  const [sent, setSent] = useState(key);
  useEffect(() => {
    const timer = setTimeout(() => setSent(key), 300);
    return () => clearTimeout(timer);
  }, [key]);
  return sent === key ? key : null;
}

/** 收进来的一屏：哪几份配置、哪些内容、密钥去哪，都定好了一次收进来。 */
export function PickStep({
  progress,
  update,
  onBack,
  onSkip,
  more,
}: {
  progress: Progress;
  update: Update;
  onBack?: () => void;
  /** 这台电脑上没有东西可收：直接进去。 */
  onSkip: () => void;
  /** 以后再收一批：库里已经有内容，也可能只是接上新装的 agent。 */
  more?: boolean;
}) {
  const { instances, loading: looking, scanError } = useAgents();
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const connect = useConnect(progress, update);
  const pass = usePassphrase(true);
  const missing = useMissing([
    "local.scan",
    "import.batch_preview",
    "import.batch_commit",
  ]);
  const before = useRef<string | null>(null);

  const sources = useMemo(
    () => sourcesOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.personas],
  );
  const vendors = useMemo(
    () => vendorsOf(instances, progress),
    [instances, progress.excluded, progress.added, progress.vendors],
  );
  const asking = useSettledKey(
    sources.length && sync && !missing
      ? JSON.stringify([sources, vendors, sync.head])
      : null,
  );
  const found = useFresh(asking, async () =>
    foundOf(
      instances,
      progress,
      await call<BatchPreview>("import.batch_preview", { sources, vendors }),
    ),
  );
  // 重读的时候旧的还在屏幕上，只是还不能收。
  const kept = useKept(found.data);
  const shown = sources.length ? kept : undefined;
  const fresh = !!found.data && !found.loading;
  const items = shown?.preview.items ?? [];
  const differences = shown?.preview.differences ?? {};
  const picks = startPicks(items, progress.picks, differences);
  const library = useFresh(sync && `names@${sync.head}`, () =>
    call<{ entries: { kind: string; id: string }[] }>("library.list"),
  );
  const used = new Set(library.data?.entries.map((e) => `${e.kind}/${e.id}`));
  // 核心不让用、又不说是哪一个的名字，问出来以后写在那一条下面。
  const [gone, setGone] = useState<Record<string, string>>({});
  const problems = nameProblems(items, picks, differences);
  for (const item of items) {
    const { on, id } = pickOf(item, picks[item.key]);
    if (!on || problems[item.key]) continue;
    if (used.has(`${item.kind}/${id}`))
      problems[item.key] =
        "库里已经有这个名字。换一个名字，两份就都留着；库里的那份不会被改。";
    else if (gone[item.key] === id)
      problems[item.key] =
        "这个名字不能用，多半是以前从库里删掉过同名的。换一个名字。";
  }
  const undecided = undecidedSecrets(items, picks);
  const choices = choicesOf(items, picks);
  const joining = more ? unbound(shown?.preview.sources ?? []) : [];
  const picked = items.filter((item) => choices[item.key]);
  const settled =
    fresh &&
    !Object.keys(problems).length &&
    !Object.keys(undecided).length &&
    (picked.length > 0 || joining.length > 0);

  const devices = useFresh(
    sync ? `devices@${sync.head}@${sync.remote}` : null,
    () => call<DeviceList>("device.list"),
  );
  // 真的要收的那一份清单：要写哪些文件、装到哪、和现在用的对不对得上。确认绑的就是它。
  const wanted = useSettledKey(
    settled
      ? JSON.stringify([
          asking,
          choices,
          sync?.remote,
          !!devices.data?.recipients,
        ])
      : null,
  );
  const plan = useFresh(wanted, () =>
    call<BatchPreview>("import.batch_preview", {
      sources,
      vendors,
      choices,
      ...(!picked.length && { connect: true }),
    }),
  );
  // 改过名字的一条一条问，找出是哪个名字不行。
  const renamed = picked.filter((item) => choices[item.key].id !== item.id);
  const asks =
    plan.error instanceof ServiceError && plan.error.code === "invalid_params"
      ? wanted
      : null;
  useEffect(() => {
    if (!asks) return;
    let live = true;
    void (async () => {
      const bad: Record<string, string> = {};
      for (const { key } of renamed) {
        const choice = choices[key];
        await call("import.batch_preview", {
          ...{ sources, vendors, choices: { [key]: choice } },
        }).catch((error) => {
          if (error instanceof ServiceError && error.code === "invalid_params")
            bad[key] = choice.id;
        });
        if (!live) return;
      }
      setGone(bad);
    })();
    return () => void (live = false);
  }, [asks]);
  const ready = settled && !!plan.data && !plan.loading;
  const last = useKept(plan.data);
  const nothing = ready && !plan.data!.changes.length;

  const set = (item: Item, patch: Partial<Picked>) =>
    update((old) => ({
      picks: {
        ...old.picks,
        [item.key]: { ...picks[item.key], ...old.picks[item.key], ...patch },
      },
    }));
  const secretTo = (item: Item, keys: string[], to: string) =>
    update((old) => ({
      picks: {
        ...old.picks,
        [item.key]: {
          ...picks[item.key],
          ...old.picks[item.key],
          secrets: {
            ...old.picks[item.key]?.secrets,
            ...Object.fromEntries(keys.map((key) => [key, to])),
          },
        } as Partial<Picked>,
      },
    }));
  /** 同名的几份都收：名字、给谁用、那几份配置的用途，一次定好。 */
  function split(group: Group, some: Item[]) {
    if (!shown) return;
    const others = new Set(used);
    for (const item of items)
      if (choices[item.key] && !some.includes(item))
        others.add(`${item.kind}/${choices[item.key].id}`);
    const next = apart({
      ...{ instances, found: shown, group, items: some, picks },
      used: others,
    });
    update((old) => ({
      picks: { ...old.picks, ...next.picks },
      personas: { ...old.personas, ...next.personas },
    }));
  }
  const just = (group: Group, one: Item) =>
    update((old) => ({
      picks: {
        ...old.picks,
        ...Object.fromEntries(
          group.items.map((item) => [
            item.key,
            {
              ...old.picks[item.key],
              on: item === one,
              ...(item === one && { id: item.id }),
            },
          ]),
        ),
      },
    }));
  const drop = (item: Item) => set(item, { on: false });

  const doubts = doubtsOf(items, picks);
  const open = doubts.filter((d) => d.answer === null).length;
  const secrets = keptOf(items, picks);
  const encrypted = picked.filter((item) => choices[item.key].encrypt);
  const synced = picked.filter((item) => wants(choices[item.key], "encrypted"));
  const local = picked.filter((item) => wants(choices[item.key], "local_only"));
  // 没有私有仓库时，文字、技能和不带密钥的连接照样能收；别的先说清楚，不让人点了才知道。
  const waiting = sync?.remote
    ? []
    : [
        { why: "密钥要加密后同步", items: synced },
        { why: "密钥只留这台电脑", items: local },
        { why: "要整份加密", items: encrypted },
      ].filter((group) => group.items.length > 0);
  const refused =
    change.end === "failed" &&
    change.error instanceof ServiceError &&
    ["blocked", "push_rejected"].includes(change.error.code);
  const cipher = encrypted.length + synced.length > 0;
  const needRemote = waiting.length > 0 || (!sync?.remote && refused);
  const needKey =
    !needRemote &&
    devices.data?.recipients === null &&
    (cipher || (refused && local.length > 0));

  const layout = (ready ? plan.data : last)?.layout;
  const conflicts = (settled && plan.data?.layout.conflicts) || [];
  const landings = layout?.landings ?? [];
  const names = (ids: string[]) =>
    ids
      .map((id) => {
        const at = landings.find((l) => l.id === id);
        return at ? landingName(at, landings) : oneLine(id);
      })
      .join("、");
  function follow(conflict: LayoutConflict) {
    for (const [key, view] of shown?.views ?? [])
      if (about(conflict, view))
        update((old) => ({
          personas: {
            ...old.personas,
            [key]: (conflict.kind === "other_set" && conflict.bound) || COMMON,
          },
        }));
  }

  async function take() {
    before.current = sync?.head ?? null;
    const outcome = await change.go(
      () =>
        run<BatchResult>("import.batch_commit", {
          sources,
          vendors,
          choices,
          ...(!picked.length && { connect: true }),
          preview: plan.data!.digest,
        }),
      (result) =>
        update({ imported: true, picks: {}, incomplete: result.incomplete }),
    );
    // 已经存进仓库，只是这台电脑没收好尾：绝不再收一次。
    if (
      outcome.status === "failed" &&
      outcome.error instanceof ServiceError &&
      outcome.error.details.published
    )
      update({ imported: true, picks: {} });
  }

  const moved = !!before.current && before.current !== sync?.head;
  const busy = change.busy || connect.busy || pass.busy;
  const held = shown?.preview.existing?.length ?? 0;
  const inLibrary =
    held > 0 ||
    !!shown?.preview.skipped.some((s) =>
      ["existing", "managed"].includes(s.reason),
    );
  const empty = fresh && !items.length;
  const none = fresh && !picked.length && !joining.length;
  /** 没有要收的了，但库里有东西：直接去下一步。 */
  const pass_on = nothing || (none && (more || moved || (empty && inLibrary)));
  const status: [boolean, ReactNode] = busy
    ? [false, change.busy ? "正在收进来，不要关" : "请等一下…"]
    : looking && !instances.length
      ? [false, "一般十秒以内"]
      : scanError
        ? [true, "没有看成这台电脑上有哪些 agent，先重试"]
        : !sources.length
          ? [instances.length > 0, instances.length ? "至少勾一份配置" : ""]
          : found.error
            ? [true, "内容没有读出来，先别往下走"]
            : open
              ? [
                  true,
                  <>
                    先回答最上面那 {open} 处。
                    <TextButton onClick={() => show("start-doubts")}>
                      回到上面
                    </TextButton>
                  </>,
                ]
              : Object.keys(problems).length
                ? [true, `有 ${Object.keys(problems).length} 个名字要改`]
                : !fresh
                  ? [false, "正在读里面的内容…"]
                  : conflicts.length
                    ? [true, "有配置和现在用的对不上，先定下来用哪个"]
                    : needRemote
                      ? [
                          true,
                          <>
                            有内容要先连上私有仓库才能收。
                            <TextButton onClick={() => show("start-remote")}>
                              去看看
                            </TextButton>
                          </>,
                        ]
                      : needKey
                        ? [
                            true,
                            <>
                              还没设恢复口令。
                              <TextButton onClick={() => show("start-pass")}>
                                去设
                              </TextButton>
                            </>,
                          ]
                        : pass_on
                          ? [false, moved ? "刚才勾的都已经在库里了" : ""]
                          : none
                            ? [false, empty ? "" : "一条都没勾"]
                            : !ready
                              ? [false, "正在核对要收的内容…"]
                              : [
                                  false,
                                  picked.length
                                    ? "只是收一份进来，不动 agent 的文件。"
                                    : "只把新的接上，不动 agent 的文件。",
                                ];
  const stopped =
    busy || !ready || needRemote || needKey || conflicts.length > 0;
  return (
    <Body
      title={
        looking && !instances.length
          ? "正在找这台电脑上的 agent"
          : more
            ? "挑要加进来的"
            : instances.length
              ? `找到 ${instances.length} 份配置，挑要收进来的`
              : scanError
                ? "没有看成这台电脑上的 agent"
                : "这台电脑上没有找到 agent"
      }
      about={
        more
          ? "只加新的内容和新装的 agent，库里已有的都不动。账号、对话记录和 agent 自己的记忆，从来不读。"
          : "账号、对话记录和 agent 自己的记忆，从来不读。"
      }
      said={
        saidOf(
          change,
          moved
            ? outcomeUnknown(change.error)
              ? "库里的内容已经更新，刚才很可能收成功了。已经在库里的不会再列出来；同名的会排在最上面让你看，不要重复勾。"
              : picked.length || !fresh
                ? "库里的内容有更新，清单已经重新读过。"
                : "库里的内容已经更新，刚才勾的都已经在库里，不用再收一次。"
            : outcomeUnknown(change.error)
              ? "还看不出这一批有没有进库，agent 的文件没有动。先到同步页同步一次，再看要不要重做。"
              : "这些内容还没有收进来，agent 的文件没有动。",
        ) ||
        connect.said ||
        pass.said
      }
      bar={
        <>
          <Now mark={status[0]}>{status[1]}</Now>
          {onBack && (
            <Button kind="txt" disabled={busy} onClick={onBack}>
              返回
            </Button>
          )}
          {missing || scanError ? null : pass_on ? (
            <Button
              kind="pri"
              disabled={busy}
              onClick={() => update({ imported: true, picks: {} })}
            >
              {more ? "这次不加，看还差什么" : "下一步"}
            </Button>
          ) : (empty && !joining.length) || (!looking && !instances.length) ? (
            <Button kind="pri" disabled={busy} onClick={onSkip}>
              先不收，进去看看
            </Button>
          ) : (
            <Button
              kind="pri"
              icon="finger"
              disabled={stopped}
              onClick={() => void take()}
            >
              {more && !picked.length && joining.length
                ? "只接上，不收内容"
                : "收进来"}
            </Button>
          )}
        </>
      }
    >
      {missing || (
        <>
          <Doubts
            doubts={doubts}
            busy={busy}
            answer={({ item, fields }, to) =>
              secretTo(
                item,
                fields.map((f) => f.key),
                to,
              )
            }
            drop={drop}
            rest={(left) =>
              secretTo(
                left[0].item,
                left.flatMap((d) => d.fields.map((f) => f.key)),
                "plain",
              )
            }
            all={() =>
              update(() => ({
                picks: doubts
                  .filter((d) => !d.plainOnly && d.answer === null)
                  .reduce(
                    (all, { item, fields: [secret] }) =>
                      sendAll(
                        all,
                        [{ item, secret, to: "encrypted" }],
                        "encrypted",
                      ),
                    picks,
                  ),
              }))
            }
          />
          {!!found.error && (
            <Reused>
              <ErrorNotice error={found.error} retry={found.reload} />
            </Reused>
          )}
          <Configs
            progress={progress}
            update={update}
            found={shown}
            fresh={fresh}
            conflicts={conflicts}
            follow={follow}
            onReload={found.reload}
            busy={busy}
            more={more}
          />
          {!!sources.length && !shown && !found.error && (
            <Bones rows={3} cols label="正在读里面的内容" />
          )}
          {shown && (
            <>
              {items.length > 0 ? (
                <>
                  <Items
                    found={shown}
                    picks={picks}
                    problems={problems}
                    reach={
                      ready
                        ? new Map(
                            plan.data!.reach.map((r) => [r.key, r.targets]),
                          )
                        : undefined
                    }
                    landing={(id) => names([id])}
                    agents={[...new Set(instances.map((i) => i.agent))]}
                    busy={busy}
                    set={set}
                    split={split}
                    just={just}
                    personas={progress.personas}
                    instances={instances}
                    fresh={fresh}
                    update={update}
                    grants={progress.vendors}
                    reload={found.reload}
                  />
                  <p className="mid">
                    除了密钥，默认都是明文。不想让仓库里出现原文的，在「挑一挑」里点那一条的「⋯」，选整份加密。以后再加密也可以，但仓库的历史里仍然有明文，去不掉。
                  </p>
                </>
              ) : (
                <p role="status">没有新的内容可以收。</p>
              )}
              <Secrets
                kept={secrets}
                plain={plainOf(items, picks)}
                remote={!!sync?.remote}
                busy={busy}
                sendAll={(to) =>
                  update(() => ({ picks: sendAll(picks, secrets, to) }))
                }
                set={(item, patch, key) =>
                  secretTo(item, [key], patch.secrets![key])
                }
              />
              {needRemote && (
                <section
                  id="start-remote"
                  className="block"
                  aria-label="没连私有仓库"
                >
                  <h2 className="mark">
                    {waiting.length ? "有内容现在还收不进来" : "先连上私有仓库"}
                  </h2>
                  <p className="mid">
                    {waiting.length
                      ? "没连私有仓库时，提示词、技能和不带密钥的连接都能收，只存在这台电脑上。下面这些还不行。「这次不收」会让它留在原来的配置里照常用；「不要密钥」只收其余的，密钥以后自己填。"
                      : "刚才因为还没有私有仓库，被挡住了。连上以后再收。"}
                  </p>
                  <NeedsRemote
                    waiting={waiting}
                    busy={busy}
                    noSecrets={(item) =>
                      secretTo(
                        item,
                        item.secrets.map((s) => s.key),
                        "discard",
                      )
                    }
                    drop={drop}
                  />
                  {waiting.length > 0 && <h2>想原样收，先连上私有仓库</h2>}
                  {connect.body}
                  <div className="line last">{connect.buttons("sec")}</div>
                </section>
              )}
              {(needKey || (cipher && !!devices.data?.recipients && !more)) && (
                <Passphrase
                  of={pass}
                  done={!needKey}
                  names={[...new Set([...encrypted, ...synced, ...local])].map(
                    (item) => oneLine(choices[item.key].id),
                  )}
                />
              )}
              {!!plan.error && settled && (
                <Reused>
                  <ErrorNotice error={plan.error} retry={plan.reload} />
                </Reused>
              )}
              {ready && !nothing && (
                <section className="block" aria-label="收进来以后">
                  <h2>收进来以后</h2>
                  {joining.length > 0 && (
                    <p>
                      会接上：{joining.map(viewName).join("、")}
                      。原来的都不动。
                    </p>
                  )}
                  {layout!.selects && (
                    <p>
                      这台电脑会用「{oneLine(layout!.layout)}」这一套，管
                      {layout!.targets.length === sources.length
                        ? `上面勾的 ${sources.length} 份配置`
                        : `：${names(layout!.targets)}`}
                      。
                    </p>
                  )}
                  {layout!.filled.length > 0 && (
                    <p>
                      原来没写平时用来做什么的，会补上：
                      {names(layout!.filled)}。
                    </p>
                  )}
                  {plan.data!.incomplete.length > 0 && (
                    <p className="mark">
                      这些别人写的技能取不全，不会收：
                      {plan.data!.incomplete.join("、")}。
                    </p>
                  )}
                  <Fold
                    title={`库里会新增或更新 ${plan.data!.changes.length} 个文件`}
                  >
                    <ul className="mono mid files-list scroll">
                      {plan.data!.changes.map((c) => (
                        <li key={c.path}>{c.path}</li>
                      ))}
                    </ul>
                  </Fold>
                </section>
              )}
              {more && (
                <Held
                  items={shown.preview.existing ?? []}
                  written={shown.preview.skipped
                    .filter((s) => s.reason === "managed")
                    .map((s) => s.path)}
                />
              )}
              <Skipped
                skipped={shown.preview.skipped.filter(
                  (s) => !(more && ["existing", "managed"].includes(s.reason)),
                )}
              />
            </>
          )}
        </>
      )}
    </Body>
  );
}

function Skipped({ skipped }: { skipped: BatchPreview["skipped"] }) {
  if (!skipped.length) return null;
  const reasons = [...new Set(skipped.map((s) => s.reason))];
  return (
    <Fold title={`跳过了 ${skipped.length} 处，看原因`}>
      <ul className="block">
        {reasons.map((reason) => (
          <li key={reason} className="tight">
            <span>{SKIPS[reason] ?? "没有收"}</span>
            {skipped
              .filter((s) => s.reason === reason)
              .map((s, index) => (
                <span key={index} className="sub">
                  <PathText path={s.path} />
                </span>
              ))}
          </li>
        ))}
      </ul>
    </Fold>
  );
}
