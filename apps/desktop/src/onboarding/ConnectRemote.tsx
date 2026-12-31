import { useState } from "react";
import { outcomeUnknown, useLocalAction, useShell } from "../common";
import type { Progress, Update } from "../pages/start/progress";
import { Ended, Field, Needs, ReadFirst, Recheck } from "./steps";
import { useChange } from "../pages/start/turns";
import type { LibraryFacts, SyncRun } from "../pages/start/types";
import { remoteProblem } from "../pages/start/validate";

/** Checks the private repository with the person, then pushes to it for the first time. */
export function ConnectRemote({
  progress,
  update,
}: {
  progress: Progress;
  update: Update;
}) {
  const run = useLocalAction();
  const change = useChange();
  const { sync } = useShell();
  const [unapproved, setUnapproved] = useState(false);
  // Which of the two steps the last answer is about.
  const [pushed, setPushed] = useState(false);
  const { remote_configured: approved, remote_url: address } = (sync ??
    {}) as LibraryFacts;
  const problem = remoteProblem(progress.remote);

  const push = () => {
    setUnapproved(false);
    setPushed(true);
    return change.go(
      () => run<SyncRun>("sync.run"),
      (result) => setUnapproved(!result.remote),
    );
  };
  async function connect() {
    setPushed(false);
    const outcome = await change.go(() =>
      run("repo.remote", { remote: progress.remote }),
    );
    if (outcome.status === "done") await push();
  }

  return (
    <Needs methods={["repo.remote", "sync.run"]}>
      <div className="ob-block">
        <Field
          label="私有仓地址"
          hint="先在 GitHub 上建一个空的私有仓库，再把地址填在这里。这台电脑要已经能用 Git 访问它。"
          placeholder="git@github.com:名字/仓库.git"
          value={progress.remote}
          onChange={(remote) => update({ remote })}
          problem={problem}
          disabled={change.busy}
        />
        <p className="muted">
          能往这个仓库推送的人和设备，写的文字同步后会自动进你的
          agent。请只用你自己的私有仓。
        </p>
        {approved && (
          <p>
            <strong>地址已经核对过，只差第一次推送。</strong>
            {address && <code> {address}</code>}
          </p>
        )}
        <Ended
          change={change}
          now={
            sync?.remote
              ? "私有仓已经连上。"
              : pushed && outcomeUnknown(change.error)
                ? "知识库在这台电脑上，第一次推送有没有到私有仓还不知道。再点一次推送是安全的：会先查私有仓。"
                : "知识库在这台电脑上，还没有推到私有仓。用同一个地址再试一次是安全的。"
          }
        />
        {unapproved && (
          <p className="warn-text" role="status">
            还没有核对过仓库地址，所以没有东西可推。请先点「核对并连接」。
          </p>
        )}
        <ReadFirst>
          <div className="actions">
            <Recheck />
            <button
              type="button"
              disabled={change.busy}
              className={approved ? "primary" : undefined}
              onClick={() => void push()}
            >
              地址已核对过，直接推送
            </button>
            <button
              type="button"
              className={approved ? undefined : "primary"}
              disabled={!!problem || change.busy}
              onClick={() => void connect()}
            >
              核对并连接
            </button>
          </div>
        </ReadFirst>
      </div>
    </Needs>
  );
}
