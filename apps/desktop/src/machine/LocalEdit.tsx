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
} from "../common";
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
    name: "收进知识库",
    about: "本机这份改动是对的，把它写回知识库，别的 agent 也会跟着更新。",
    go: "收进知识库",
    done: "已收进知识库，存在本机，还没推送",
  },
  restore: {
    name: "恢复成知识库的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
    done: "已恢复成知识库的样子，原来的内容有备份",
  },
  unmanage: {
    name: "不再管理这一处",
    about: "保留本机现在的内容，Continuo 以后不写这里。",
    go: "不再管理这一处",
    done: "这一处以后不归 Continuo 管，本机内容没有动",
  },
};

/** What 恢复 means here: the library may want nothing, or its newer version may still wait. */
const RESTORE = {
  gone: {
    name: "从本机移除",
    about: "知识库里已经没有这处内容。现在的内容会先备份，再移除。",
    go: "从本机移除",
    done: "已从本机移除，原来的内容有备份",
  },
  left: {
    name: "从本机移除",
    about: "布局已经不用这处内容。现在的内容会先备份，再移除。",
    go: "从本机移除",
    done: "已从本机移除，原来的内容有备份",
  },
  leaving: {
    name: "恢复成上次批准的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
    done: "已恢复成上次批准的样子，原来的内容有备份。现在可以去同步页接受移除",
  },
  waiting: {
    name: "恢复成上次批准的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
    done: "已恢复成上次批准的样子，原来的内容有备份。再同步一次，新版本就会接着处理",
  },
};
const LEFT = {
  left: "这一处被手改过，所以没有跟着移除。可以移除，也可以留给自己管。",
  waiting:
    "这一处被手改过。先恢复成上次批准的样子，才能在同步页接受这个落点的移除。",
};
/** Why the edit cannot simply go into the library, when it cannot. */
function limits(
  actions: ReclaimAction[],
  candidates: number,
  shared: boolean,
): string | null {
  if (actions.includes("reclaim")) return null;
  if (!actions.length)
    return shared
      ? "别的落点还在用这一处，请到那个落点决定。"
      : "这里现在不能决定。先同步一次，再点「刷新」。";
  if (!actions.includes("unmanage"))
    return "这一处还有知识库的新版本在等你决定，或者你选过不要，所以现在只能恢复成上次批准的样子。你改的内容会被换掉，要留的字请先抄出来。恢复以后，在等决定的，同步一次就会接着处理；选过不要的，到同步页重新决定。";
  return candidates > 1
    ? `这一处由 ${candidates} 条内容拼成，认不出手改的是哪一条，所以不能直接收进知识库。要留的字请先抄进知识库里对应的那一条。`
    : "这一处的改动不能直接收进知识库。要留的字请先抄出来。";
}

/** One place changed by hand: what changed, the ways to settle it, then the real preview. */
export function LocalEdit({
  region: { region, actions, other_targets, candidates, desired },
  left,
  byHand,
  round,
  change,
}: {
  region: Region;
  /** The layout no longer has this landing here: what became of the rest of it. */
  left?: LeftBehind["state"];
  /** The file has to be put right by hand first; the landing says how. */
  byHand?: boolean;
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
  const waiting = actions.length === 1 && actions[0] === "restore";
  const about = (action: ReclaimAction) =>
    action !== "restore"
      ? ACTIONS[action]
      : left
        ? RESTORE[left === "waiting" ? "leaving" : "left"]
        : waiting
          ? RESTORE.waiting
          : desired === null
            ? RESTORE.gone
            : ACTIONS.restore;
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
  const limit = left
    ? LEFT[left]
    : byHand
      ? "先照上面写的手工改这个文件，再点「刷新」。"
      : limits(actions, candidates.length, other_targets.length > 0);
  const name = `处理 ${place(region.path)}`;
  return (
    <section className="inset" aria-label={name}>
      <h3>
        <PathText path={region.path} />
      </h3>
      <p className="muted">
        {keyOf(region.locator)}
        来自{" "}
        {candidates.map((c) => nameOf(c.kind, c.id)).join("、") || "知识库"}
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
      {limit && <p>{limit}</p>}
      {actions.length > 0 && !settleable && (
        <NotYet>看清楚手改了什么，再收进知识库、恢复或不再管理。</NotYet>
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
              <h4>知识库里会改</h4>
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
          <p>改动已经留在知识库里，但接着写到各个 agent 时没有完成：</p>
          <ErrorNotice
            error={new ServiceError(failure.code, failure.message)}
          />
        </>
      )}
      <ReceiptId id={done.receipt} />
    </>
  );
}
