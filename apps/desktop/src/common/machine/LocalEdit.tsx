import { useState } from "react";
import {
  call,
  DiffView,
  Effects,
  ErrorNotice,
  Files,
  NotYet,
  PathText,
  patient,
  place,
  ServiceError,
  useConnection,
  useLoad,
  useNames,
  useTitle,
  visible,
} from "..";
import type { Change } from "./change";
import { keyOf, ReceiptId, WritesOff } from "./parts";
import type {
  LeftBehind,
  Reclaimed,
  ReclaimAction,
  ReclaimPreview,
  Region,
} from "./types";

export const ACTIONS: Record<
  ReclaimAction,
  { name: string; about: string; go: string; done: string }
> = {
  reclaim: {
    name: "收进库里",
    about: "用这里的改动更新库里那份，其他用它的配置也会跟着变。",
    go: "收进库里",
    done: "已收进库里，存在本机，还没推送",
  },
  restore: {
    name: "恢复成库里的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
    done: "已恢复成库里的样子，原来的内容有备份",
  },
  unmanage: {
    name: "不再管理这一处",
    about: "保留本机现在的内容，Continuo 以后不写这里。",
    go: "不再管理这一处",
    done: "这一处以后不归 Continuo 管，本机内容没有动",
  },
};

/** What 恢复 means where the configuration is no longer used here. */
const RESTORE: Record<LeftBehind["state"], (typeof ACTIONS)["restore"]> = {
  left: {
    name: "从本机移除",
    about: "已经没有配置用这处内容。现在的内容会先备份，再移除。",
    go: "从本机移除",
    done: "已从本机移除，原来的内容有备份",
  },
  waiting: {
    name: "恢复成上次同意的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
    done: "已恢复成上次同意的样子，原来的内容有备份。现在可以到「待处理」里同意移除",
  },
};
const LEFT = {
  left: "这一处被手改过，所以没有跟着移除。可以移除，也可以留给自己管。",
  waiting:
    "这一处被手改过。先恢复成上次同意的样子，才能到「待处理」里同意移除这份配置。",
};

/** One place a configuration left that was changed by hand: what changed, the ways to settle it,
 * then the real preview. What is changed in one that is in use is settled in 待处理. */
export function LocalEdit({
  region: { region, actions, other_targets, candidates },
  left,
  round,
  change,
}: {
  region: Region;
  /** What became of the rest of the configuration. */
  left: LeftBehind["state"];
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const nameOf = useNames();
  const [chosen, setChosen] = useState<ReclaimAction | null>(null);
  const address = {
    target: region.target,
    path: region.path,
    ...(region.locator ? { locator: region.locator } : {}),
  };
  const previewing = can("local.reclaim_preview") === "ready";
  const settleable = actions.length > 0 && previewing;
  const about = (action: ReclaimAction) =>
    action === "restore" ? RESTORE[left] : ACTIONS[action];
  // What was changed is the same whichever way it is settled, so it is shown before choosing;
  // without an action the service answers nothing else.
  const seen = useLoad(previewing ? `edit#${round}` : null, () =>
    patient(() =>
      call<Pick<ReclaimPreview, "edit">>("local.reclaim_preview", address),
    ),
  );
  const edit = seen.data?.edit;
  const { data, error, loading, reload } = useLoad(
    chosen && previewing ? `${chosen}#${round}` : null,
    () =>
      patient(() =>
        call<ReclaimPreview>("local.reclaim_preview", {
          ...address,
          action: chosen,
        }),
      ),
  );
  const name = `处理 ${place(region.path)}`;
  return (
    <section className="inset" aria-label={name}>
      <h3>
        <PathText path={region.path} />
      </h3>
      <p className="muted">
        {keyOf(region.locator)}
        来自 {candidates.map((c) => nameOf(c.kind, c.id)).join("、") || "库里"}
        {/* Nobody uses what a landing left; there it names who has the same entry elsewhere. */}
        {left !== "left" &&
          other_targets.length > 0 &&
          ` · ${other_targets.map(title).join("、")} 也在用`}
      </p>
      {seen.loading && <p role="status">正在看改了什么…</p>}
      {!!seen.error && (
        <ErrorNotice error={seen.error} retry={seen.reload} retryLabel="重试" />
      )}
      {edit && (
        <>
          <h4>本机改了什么</h4>
          {edit.diff ? (
            <DiffView diff={visible(edit.diff)} />
          ) : (
            <p className="muted">
              没有留着上次写入的内容，所以列不出改了哪些字。
            </p>
          )}
          {edit.truncated && <p className="muted">差异太长，没有全部显示。</p>}
        </>
      )}
      <p>{LEFT[left]}</p>
      {actions.length > 0 && !settleable && (
        <NotYet>看清楚手改了什么，再收进库里、恢复或不再管理。</NotYet>
      )}
      {settleable && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>怎么处理</legend>
          {actions.map((a) => (
            <label key={a}>
              <input
                type="radio"
                name={`${region.path}\0${region.locator}`}
                checked={chosen === a}
                onChange={() => setChosen(a)}
              />
              <span>
                <strong>{about(a).name}</strong>
                <small>{about(a).about}</small>
              </span>
            </label>
          ))}
        </fieldset>
      )}
      {loading && <p role="status">正在预览…</p>}
      {!!error && (
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
      )}
      {chosen && data && (
        <>
          {data.source.length > 0 && (
            <>
              <h4>库里会改</h4>
              <Files files={data.source} />
            </>
          )}
          <h4>本机文件会改</h4>
          <Files files={data.native} empty="本机文件不动。" />
          {left !== "left" && data.other_targets.length > 0 && (
            <p>也会影响：{data.other_targets.map(title).join("、")}。</p>
          )}
          <Effects effects={data.effects} />
          {can("local.reclaim") === "ready" ? (
            <div className="actions">
              <button
                type="button"
                className="primary"
                disabled={change.busy}
                onClick={() =>
                  void change.run<Reclaimed>(
                    "local.reclaim",
                    { ...address, action: chosen, plan: data.binding },
                    (done) => (
                      <ReclaimReceipt done={done} what={about(chosen).done} />
                    ),
                  )
                }
              >
                {about(chosen).go}
              </button>
            </div>
          ) : (
            <WritesOff />
          )}
        </>
      )}
    </section>
  );
}

export function ReclaimReceipt({
  done,
  what,
}: {
  done: Reclaimed;
  what: string;
}) {
  const failure = done.apply?.error;
  return (
    <>
      <strong>{what}</strong>
      {failure && (
        <>
          <p>改动已经留在库里，但接着写到各个 agent 时没有完成：</p>
          <ErrorNotice
            error={new ServiceError(failure.code, failure.message)}
          />
        </>
      )}
      <ReceiptId id={done.receipt} />
    </>
  );
}
