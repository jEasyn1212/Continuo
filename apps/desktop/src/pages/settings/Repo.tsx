import { useState } from "react";
import { ErrorNotice, useShell, useDraft, visible } from "../../common";
import { Bones, Button, Field, Part, Reused, Setting } from "../../design";
import { Can, Outcome, useChange } from "../../common/sync/change";
import { findingsOf, type Status } from "../../common/sync/model";
import {
  StatusArea,
  checkOnly,
  Stopped,
  Repair,
  Rebuild,
} from "../sync/Repair";
import { to } from "../../shell/route";

export function Repo() {
  const { sync, syncError, refresh } = useShell();
  return (
    <>
      <StatusArea status={sync}>
        {(current) => (
          <div className="stack">
            <Repository status={current} />
          </div>
        )}
      </StatusArea>
      {!sync &&
        (syncError ? (
          <Reused>
            <ErrorNotice error={syncError} retry={refresh} />
          </Reused>
        ) : (
          <Bones rows={4} />
        ))}
    </>
  );
}
function Repository({ status }: { status: Status & { remote_url?: string } }) {
  const { refresh } = useShell();
  const [edit, setEdit] = useState(false);
  const [remote, setRemote] = useState("");
  useDraft(!!remote, "私有仓库地址");
  const [build, setBuild] = useState(false);
  const change = useChange(refresh, [
    status.remote,
    status.remote_configured,
    status.remote_url,
  ]);
  const rebuild = useChange(refresh, status.head);
  const fail = change.result?.kind === "failed" ? change.result.error : null;
  const stuck = findingsOf(fail).some((f) => f.commit);
  const known = status.remote !== null || status.remote_configured === true;
  const none = status.remote_configured === false;
  const busy = change.busy || rebuild.busy;
  return (
    <>
      <Part title="私有仓库">
        <Setting
          name={
            <span className="mono">
              {none
                ? "还没填地址"
                : status.remote_url
                  ? visible(status.remote_url)
                  : known
                    ? "已经设置，地址读不到"
                    : "还不知道有没有设置地址"}
            </span>
          }
          about="除了密钥和你选择加密的文件，内容都是明文，所以要一直设成私有。"
        >
          {!edit && (
            <Can method="repo.remote">
              <Button disabled={busy} onClick={() => setEdit(true)}>
                {known ? "换地址…" : "填地址…"}
              </Button>
            </Can>
          )}
        </Setting>
        {edit && (
          <Can method="repo.remote">
            <form
              className="setting-edit"
              onSubmit={async (e) => {
                e.preventDefault();
                if (!remote.trim() || busy) return;
                const result = await change.change(
                  () => change.run("repo.remote", { remote: remote.trim() }),
                  "地址设置好了。点「立即同步」，成功后才算有备份。",
                );
                if (result?.status === "done") {
                  setEdit(false);
                  setRemote("");
                }
              }}
            >
              <Field
                label="新地址"
                note="先在 GitHub 上建一个空的私有仓库。换了以后，别的电脑也要跟着换。"
              >
                <input
                  className="in mono"
                  disabled={busy}
                  autoFocus
                  aria-label="新地址"
                  placeholder="git@github.com:名字/仓库.git"
                  autoComplete="off"
                  spellCheck={false}
                  value={remote}
                  onChange={(e) => setRemote(e.target.value)}
                />
              </Field>
              <div className="actions">
                <Button
                  kind="txt"
                  disabled={busy}
                  onClick={() => {
                    setEdit(false);
                    setRemote("");
                  }}
                >
                  取消
                </Button>
                <Button
                  kind="pri"
                  type="submit"
                  icon="finger"
                  disabled={busy || !remote.trim()}
                >
                  核对并换过去
                </Button>
              </div>
            </form>
          </Can>
        )}
      </Part>
      <Part title="检查和修复">
        <Setting
          name="检查要推的内容"
          about="看有没有密钥、大文件这类不该进仓库的。只看，不推"
        >
          <Can method="sync.check">
            <Button disabled={busy} onClick={() => void checkOnly(change)}>
              检查
            </Button>
          </Can>
        </Setting>
        {change.result && (
          <Reused>
            <Outcome
              of={change}
              explain={(error) => <Stopped error={error} />}
            />
            <a className="link" href={to("sync")}>
              去同步
            </a>
          </Reused>
        )}
        <Setting
          name="从仓库重建"
          about={
            status.remote === null
              ? "还没有成功推送过，暂时没有干净的版本可以用来重建。"
              : "没推上去的改动会移到一边留着，不会丢。"
          }
        >
          {!stuck && (
            <Can method="sync.rebuild">
              <Button
                disabled={busy || status.remote === null}
                aria-expanded={build}
                onClick={() => setBuild(!build)}
              >
                {build ? "收起" : "重建…"}
              </Button>
            </Can>
          )}
        </Setting>
        {build && !stuck && (
          <Reused>
            <Rebuild status={status} stuck={[]} change={rebuild} />
          </Reused>
        )}
        {rebuild.result && (
          <Reused>
            <Outcome of={rebuild} />
          </Reused>
        )}
        <Repair
          repository
          status={status}
          failure={fail}
          reread={() => {
            change.clear();
            refresh();
          }}
        />
      </Part>
    </>
  );
}
