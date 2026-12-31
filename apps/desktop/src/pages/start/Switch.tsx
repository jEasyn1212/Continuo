import { useEffect, useState, type ReactNode } from "react";
import {
  call,
  ErrorNotice,
  nothingToTake,
  OldLinks,
  ServiceError,
  skipParams,
  useAgents,
  useConnection,
  useLinkChoice,
  useLocalAction,
  useShell,
  useTitleIn,
  VariableForm,
  type LocalStatus,
  type TakenOver,
  type TakeoverPreview,
  type Variable,
} from "../../common";
import { Bones, Button, Choice, Fold, Reused } from "../../design";
import { merge, takeoverDependents } from "../../onboarding/labels";
import type { Progress, Update } from "../../onboarding/progress";
import { useChange, useFresh, useKept } from "../../onboarding/steps";
import type { LayoutChange, SyncRun } from "../../onboarding/types";
import { useReadFirst } from "./Connect";
import { Each } from "./Each";
import {
  Body,
  Lines,
  Now,
  Recheck,
  saidOf,
  useConfigName,
  useMissing,
} from "./parts";
import { Blocked, changedIn, Plan } from "./Plan";

type Way = "import" | "more" | "restore";
interface Props {
  progress: Progress;
  update: Update;
  way: Way;
  /** 这台电脑以前换过一次。 */
  taken: boolean;
  /** 这台电脑还打不开密钥。 */
  locked?: boolean;
  onDone: (result: TakenOver) => void;
}

/** 最后一步：先定用哪一套，再看完整的计划，一次换过去。 */
export function Switch(props: Props) {
  const { layout, layouts, loading } = useAgents();
  if (!layout && loading && !layouts.length)
    return (
      <Body title="看一遍要换什么" bar={<Now>正在读…</Now>}>
        <Bones rows={5} cols />
      </Body>
    );
  return layout ? <Take {...props} /> : <Choose {...props} />;
}

const later = (way: Way) => (way === "import" ? "先不换" : "先不写");

/** 用哪一套：这台电脑管哪几份配置。收进来时通常已经定了，做到一半停下才会到这里。 */
function Choose({ progress, update, way }: Props) {
  const { layouts, layoutsError, reload } = useAgents();
  const { sync } = useShell();
  const run = useLocalAction();
  const title = useTitleIn();
  const change = useChange();
  const missing = useMissing(["layout.preview_switch", "layout.select"]);
  const [chosen, setChosen] = useState<string | null>(null);
  const id =
    chosen ??
    (layouts.length === 1 && !layouts[0].problem ? layouts[0].id : null);
  const preview = useFresh(
    id && sync && !missing ? `${id}@${sync.head}` : null,
    () => call<LayoutChange>("layout.preview_switch", { layout: id }),
  );
  const picked = layouts.find((l) => l.id === id);
  const catching = useCatchUp(progress, update);
  return (
    <Body
      title={way === "restore" ? "写进这台电脑" : "这台电脑用哪一套"}
      about="一套写着哪些配置由 Continuo 写、各给什么内容。先选一套，再看一遍要写的文件。"
      said={catching.said || saidOf(change, "还没有选好，agent 的文件没有动。")}
      bar={
        <>
          <Now>{change.busy ? "请等一下…" : "选了还不会写任何文件"}</Now>
          <Button
            kind="txt"
            disabled={change.busy}
            onClick={() => update({ takeoverLater: true })}
          >
            {later(way)}
          </Button>
          {!missing && layouts.length > 0 && (
            <Button
              kind="pri"
              disabled={!preview.data || preview.loading || change.busy}
              onClick={() =>
                void change.go(() =>
                  run("layout.select", {
                    layout: id,
                    plan: preview.data!.digest,
                  }),
                )
              }
            >
              用这一套，看要写什么
            </Button>
          )}
        </>
      }
    >
      {progress.imported && (
        <p className="mark">
          内容已经在库里，只是这台电脑还没收尾。不要再收一次，做完这一步就行。
        </p>
      )}
      {catching.body}
      {missing ||
        (layoutsError ? (
          <Reused>
            <ErrorNotice error={layoutsError} retry={reload} />
          </Reused>
        ) : !layouts.length ? (
          <p>
            这个库里还没有写给 agent
            的安排。先收一次内容，就会自动生成；现在可以先进去看看。
          </p>
        ) : (
          <section className="block">
            <h2>用哪一套</h2>
            <div role="radiogroup" aria-label="用哪一套">
              {layouts.map((l) => (
                <Choice
                  key={l.id}
                  name="layout"
                  checked={l.id === id}
                  disabled={!!l.problem || change.busy}
                  onChange={() => setChosen(l.id)}
                  title={l.title ?? l.id}
                >
                  {l.problem
                    ? "这一套有问题，先不能用"
                    : l.targets.map((t) => title(t.id, l)).join("、") ||
                      "一份配置都没有"}
                  {l.needs.length > 0 && `。要先填 ${l.needs.join("、")}`}
                  {l.description && (
                    <>
                      <br />
                      {l.description}
                    </>
                  )}
                </Choice>
              ))}
            </div>
            {preview.error ? (
              <Reused>
                <ErrorNotice error={preview.error} retry={preview.reload} />
              </Reused>
            ) : (
              preview.data && (
                <p className="mid">
                  {preview.data.added.length === picked?.targets.length
                    ? "选它以后，上面这几份都由 Continuo 写。"
                    : `选它以后，这台电脑由 Continuo 写：${
                        preview.data.added
                          .map((t) => title(t.id, picked))
                          .join("、") || "没有新的"
                      }。`}
                </p>
              )
            )}
          </section>
        ))}
    </Body>
  );
}

/** 库往前走了、这台电脑用的那一份还没跟上：同步一次就好。留给人做的事记下来。 */
export function useCatchUp({ byHand }: Progress, update: Update) {
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const read = useReadFirst();
  const missing = useMissing(["sync.run"]);
  const behind = !!sync && sync.checkout !== sync.head;
  const busy = change.busy || read.change.busy;
  return {
    behind,
    busy,
    said: read.said || saidOf(change, "这台电脑还没有换到最新的内容。"),
    body: behind ? (
      <section className="block" aria-label="先同步一次">
        <div className="line apart">
          <p className="mark grow">
            这台电脑用的那一份还不是最新的，先同步一次。
          </p>
          {!missing && (
            <Button
              disabled={busy}
              onClick={async () => {
                if (!(await read.first())) return;
                await change.go(
                  () => run<SyncRun>("sync.run"),
                  ({ apply }) =>
                    update((old) => ({
                      byHand: [
                        ...new Set([
                          ...old.byHand,
                          ...(apply?.manual_steps ?? []),
                        ]),
                      ],
                    })),
                );
              }}
            >
              {read.asks ? "知道了，同步" : "同步"}
            </Button>
          )}
        </div>
        {missing || read.text}
      </section>
    ) : byHand.length > 0 ? (
      <Lines title="同步好了，还要你自己做" items={byHand} mark />
    ) : null,
  };
}

/** 这一套要每台电脑自己填的文件夹，填好了用到它的那几份才写得了。 */
function useVariables() {
  const { layout } = useAgents();
  const { sync } = useShell();
  const { can } = useConnection();
  const run = useLocalAction();
  const change = useChange();
  const lacking = !!layout?.targets.some((t) => t.status.state === "pending");
  const ready = (
    ["layout.vars", "layout.preview_vars", "layout.set_vars"] as const
  ).every((method) => can(method) === "ready");
  const list = useFresh(
    layout && lacking && ready ? `vars@${layout.id}@${sync?.head}` : null,
    () => call<{ vars: Variable[] }>("layout.vars"),
  );
  // 重读的时候，已经填的字还在。
  const vars = useKept(list.data)?.vars;
  return {
    busy: change.busy,
    said: saidOf(change, "还没有设好，agent 的文件没有动。"),
    body: lacking && ready && (
      <section className="block" aria-label="这台电脑自己的文件夹">
        <h2 className="mark">先填这台电脑自己的文件夹</h2>
        <p className="mid">
          有几个值每台电脑各填各的，多半是文件夹的位置。填好以后，用到它的那几份才能写。只存在这台电脑上，不会同步。
        </p>
        <Reused>
          {list.error ? (
            <ErrorNotice error={list.error} retry={list.reload} />
          ) : !vars ? (
            <Bones rows={2} label="正在读要填的值" />
          ) : (
            <VariableForm
              rows={vars.filter((v) => v.value === null)}
              stamp={sync?.head ?? ""}
              busy={change.busy}
              onSet={(wanted, done) =>
                void change.go(() => run("layout.set_vars", wanted), done)
              }
            />
          )}
        </Reused>
      </section>
    ),
  };
}

const WORDS: Record<Way, { title: string; about: string; go: string }> = {
  import: {
    title: "让 agent 换用这一份",
    about:
      "换过去以后，下面这几份配置由 Continuo 写。中途出错会全部退回，以后也能一键还原。",
    go: "换过去",
  },
  more: {
    title: "写进 agent",
    about:
      "把刚加进来的写进 agent。写之前先备份，中途出错会全部退回，以后也能一键还原。",
    go: "换过去",
  },
  restore: {
    title: "写进这台电脑",
    about: "看一遍再写。写之前先备份，中途出错会全部退回，以后也能一键还原。",
    go: "写进去",
  },
};

function Take({ progress, update, way, taken, locked, onDone }: Props) {
  const { sync } = useShell();
  const { layout } = useAgents();
  const run = useLocalAction();
  const change = useChange();
  const missing = useMissing(["local.takeover_preview", "local.takeover"]);
  const [agents, setAgents] = useState<string[]>([]);
  const skip = { agents, set: setAgents };
  const choice = useLinkChoice();
  const catching = useCatchUp(progress, update);
  const variables = useVariables();
  const params = { ...skipParams(skip), ...choice.params };
  const plan = useFresh(
    sync && layout && !missing
      ? `${layout.id}@${sync.head}@${sync.checkout}#${JSON.stringify(params)}`
      : null,
    () => call<TakeoverPreview>("local.takeover_preview", params),
  );
  const { data } = plan;
  const settled = !!data && nothingToTake(data);
  // 看到计划时就记下来：换过去这一下可能是在终端里做的。
  useEffect(() => {
    if (data?.ready)
      update((old) => ({
        connections: merge(old.connections, takeoverDependents(data)),
      }));
  }, [data, update]);
  const busy = change.busy || catching.busy || variables.busy;
  const words = WORDS[way];
  const links = choice.links.length - choice.chosen.length;
  const status: [boolean, ReactNode] = change.busy
    ? [false, "正在写，不要关"]
    : missing || plan.error
      ? [false, ""]
      : !data
        ? [false, "正在列出要改的文件…"]
        : settled
          ? [false, "agent 的文件已经和库里一样，这一步不用做"]
          : links > 0
            ? [true, `还有 ${links} 个旧链接没定，看上面`]
            : !data.ready
              ? [true, "还不能换，看上面的原因"]
              : [
                  false,
                  way === "restore"
                    ? "还没动 agent 的任何文件"
                    : "内容已经收进来了。先不换也行，以后在「设置」里接着做",
                ];
  return (
    <Body
      title={words.title}
      about={words.about}
      said={
        saidOf(
          change,
          "还没有显示换成功。上面的计划是重新读的，agent 的文件以它为准。",
        ) ||
        catching.said ||
        variables.said
      }
      bar={
        <>
          <Now mark={status[0]}>{status[1]}</Now>
          {settled ? (
            <Button
              kind="pri"
              disabled={busy}
              onClick={() => update({ takeoverLater: true })}
            >
              下一步
            </Button>
          ) : (
            <>
              <Button
                disabled={busy}
                onClick={() => update({ takeoverLater: true })}
              >
                {later(way)}
              </Button>
              {data?.ready && (
                <Button
                  kind="pri"
                  icon="finger"
                  disabled={plan.loading || busy || !choice.settled}
                  onClick={() =>
                    void change.go(
                      () =>
                        run<TakenOver>("local.takeover", {
                          ...params,
                          plan: data.plan,
                        }),
                      onDone,
                    )
                  }
                >
                  {change.busy ? "正在写…" : words.go}
                </Button>
              )}
            </>
          )}
        </>
      }
    >
      {catching.body}
      {taken && !settled && (
        <p>
          这台电脑以前换过一次。这次收进来的，原来那份还在 agent
          自己的文件夹里；再换一次，才会用上库里的那份，在这之前 Continuo
          写不进那个 agent。以后要还原，先还原这一次，再还原上一次。
        </p>
      )}
      {variables.body}
      {/* 哪些链接要问由它自己从计划里认，所以没有时也得在。 */}
      <Reused>
        <OldLinks choice={choice} plan={data} busy={busy} again={plan.reload} />
      </Reused>
      {missing ||
        (plan.error ? (
          <Reused>
            <ErrorNotice error={plan.error} retry={plan.reload} />
          </Reused>
        ) : !data ? (
          <Bones rows={6} cols label="正在列出要改的文件" />
        ) : (
          <>
            <Blocked
              plan={data}
              skip={skip}
              why={<Reasons />}
              retry={
                <Button disabled={plan.loading || busy} onClick={plan.reload}>
                  {plan.loading ? "正在核对…" : "处理好了，重新核对"}
                </Button>
              }
            />
            {(!settled || changedIn(data).length > 0) && (
              <Plan plan={data} skip={skip} locked={locked} />
            )}
          </>
        ))}
      {way === "restore" && !missing && !settled && layout && (
        <Fold title="只写其中几份">
          <Each targets={layout.targets} busy={busy} update={update} />
        </Fold>
      )}
      {change.end === "elsewhere" && <Recheck />}
    </Body>
  );
}

/** 算不出来的那几份，各自是什么原因。 */
function Reasons() {
  const title = useConfigName();
  const { can } = useConnection();
  const status = useFresh(can("local.status") === "ready" ? "why" : null, () =>
    call<LocalStatus>("local.status"),
  );
  return (
    <>
      {status.data?.unavailable.map((u) => (
        <div key={u.target} className="tight">
          <strong>{title(u.target)}</strong>
          <Reused>
            <ErrorNotice
              error={
                new ServiceError(
                  u.error.code,
                  u.error.message,
                  u.error.details ?? undefined,
                )
              }
            />
          </Reused>
        </div>
      ))}
      <p className="mid">也可以先不换：库里的内容照样能看能改。</p>
    </>
  );
}
