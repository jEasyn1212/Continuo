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
  useTitle,
  visible,
} from "../common";
import type { Change } from "./change";
import { keyOf, ReceiptId, WritesOff } from "./parts";
import type { Reclaimed, ReclaimAction, ReclaimPreview, Region } from "./types";

const ACTIONS: Record<
  ReclaimAction,
  { name: string; about: string; go: string }
> = {
  reclaim: {
    name: "收进知识库",
    about: "本机这份改动是对的，把它写回知识库，别的 agent 也会跟着更新。",
    go: "收进知识库",
  },
  restore: {
    name: "恢复成知识库的样子",
    about: "本机这份改动不要了。现在的内容会先备份。",
    go: "恢复这一处",
  },
  unmanage: {
    name: "不再管理这一处",
    about: "保留本机现在的内容，Continuo 以后不写这里。",
    go: "不再管理这一处",
  },
};

/** One place changed by hand: what changed, three ways to settle it, then the real preview. */
export function LocalEdit({
  region: { region, actions, other_targets, candidates },
  round,
  change,
}: {
  region: Region;
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const [chosen, setChosen] = useState<ReclaimAction | null>(null);
  const address = {
    target: region.target,
    path: region.path,
    ...(region.locator ? { locator: region.locator } : {}),
  };
  // What was changed is the same whichever way it is settled, so it is shown before choosing.
  const action = chosen ?? actions[0];
  const settleable =
    actions.length > 0 && can("local.reclaim_preview") === "ready";
  const { data, error, loading, reload } = useLoad(
    settleable ? `${action}#${round}` : null,
    () =>
      patient(() =>
        call<ReclaimPreview>("local.reclaim_preview", { ...address, action }),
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
        来自 {candidates.map((c) => c.id).join("、") || "知识库"}
        {other_targets.length > 0 &&
          ` · ${other_targets.map(title).join("、")} 也在用`}
      </p>
      {data && (
        <>
          <h4>本机改了什么</h4>
          {data.edit.diff ? (
            <DiffView diff={visible(data.edit.diff)} />
          ) : (
            <p className="muted">
              没有留着上次写入的内容，所以列不出改了哪些字。
            </p>
          )}
          {data.edit.truncated && (
            <p className="muted">差异太长，没有全部显示。</p>
          )}
        </>
      )}
      {!actions.length && (
        <p>
          这里看不出改的是哪一条内容，所以不能替你收回或恢复。请把要留的改动抄进知识库里对应的那一条，再把文件里这一段改回上次写入的样子，然后点「刷新」。
        </p>
      )}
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
                <strong>{ACTIONS[a].name}</strong>
                <small>{ACTIONS[a].about}</small>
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
          {data.other_targets.length > 0 && (
            <p>也会影响：{data.other_targets.map(title).join("、")}。</p>
          )}
          <Effects effects={data.effects} />
          {chosen === "unmanage" && data.effects.length > 0 && (
            <p className="muted">
              这里的「删除」是去掉 Continuo 的管理记录，文件里的字不动。
            </p>
          )}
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
                    (done) => <ReclaimReceipt done={done} />,
                  )
                }
              >
                {ACTIONS[chosen].go}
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

const DONE: Record<ReclaimAction, string> = {
  reclaim: "已收进知识库，存在本机，还没推送",
  restore: "已恢复成知识库的样子，原来的内容有备份",
  unmanage: "这一处以后不归 Continuo 管，本机内容没有动",
};
function ReclaimReceipt({ done }: { done: Reclaimed }) {
  const failure = done.apply?.error;
  return (
    <>
      <strong>{DONE[done.action]}</strong>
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
