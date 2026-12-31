import { useState } from "react";
import {
  BranchNote,
  call,
  ErrorNotice,
  oneLine,
  Panel,
  patient,
  ServiceError,
  useConnection,
  visible,
} from "../common";
import { Receipt, Unfinished, type Done } from "./acting";
import { useActing } from "../common/entry/acting";
import { ImpactView } from "./Impact";
import type { Pin, Update, Written } from "../common/entry/types";

const SAFE = "库里存的快照没有动，照常可用。";
/** Only what the lock says about the source changes. */
const sameCommit = ({ source }: Update) => source.commit === source.from_commit;
const Commit = ({ id }: { id: string }) => (
  <code title={id}>{oneLine(id).slice(0, 12)}</code>
);

/**
 * Where a third-party skill comes from, and a newer version of it: fetched and compared only
 * when asked, stored only after it was looked at.
 */
export function Source({
  id,
  title,
  pins,
  reread,
}: {
  id: string;
  title: string;
  pins: Pin[];
  reread: () => void;
}) {
  const { can } = useConnection();
  // What the lock says; `undefined` where its variants do not agree.
  const recorded = pins.every((p) => p.branch === pins[0].branch)
    ? (pins[0].branch ?? "")
    : undefined;
  const [branch, setBranch] = useState(recorded ?? "");
  const [asking, setAsking] = useState(false);
  /** The last answer, and the branch it is about. */
  const [found, setFound] = useState<{
    branch: string;
    update?: Update;
    error?: unknown;
  } | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  const acting = useActing(reread, pins);
  const busy = asking || acting.busy;
  const wanted = branch.trim();
  const lookable = can("vendor.preview_update");
  const update = found?.update;
  const where = (name: string) =>
    name ? `「${oneLine(name)}」分支` : "默认分支";

  /** An empty name is the default branch; left out, the recorded one stays. */
  const follow = (name: string) => (name === recorded ? {} : { branch: name });
  const look = async () => {
    setAsking(true);
    setFound(null);
    setDone(null);
    acting.clear();
    const params = { id, ...follow(wanted) };
    const answer = await patient(() =>
      call<Update>("vendor.preview_update", params),
    ).then(
      (data) => ({ update: data }),
      (error: unknown) => ({ error }),
    );
    setFound({ branch: wanted, ...answer });
    setAsking(false);
  };
  const store = async (update: Update) => {
    const outcome = await acting.run<Written>("vendor.update", {
      id,
      commit: update.source.commit,
      ...follow(found!.branch),
      plan: update.plan,
    });
    if (outcome.status === "done") {
      setDone({
        what: sameCommit(update)
          ? `「${oneLine(title)}」以后跟来源的${where(found!.branch)}`
          : `「${oneLine(title)}」换成了来源上的 ${update.source.commit.slice(0, 12)}`,
        written: outcome.data,
        preview: update,
      });
      setFound(null);
    }
    // What was looked at is not what would be stored any more.
    if (outcome.status === "stale") setFound(null);
  };

  return (
    <Panel title="来源和更新">
      <ul className="rows" aria-label="来源">
        {pins.map((pin) => (
          <li key={pin.variant}>
            <dl className="facts library-wide">
              {pins.length > 1 && (
                <div>
                  <dt>哪一份</dt>
                  <dd>
                    {pin.variant === "default"
                      ? "一般 agent 用的"
                      : `给 ${oneLine(pin.variant)} 的`}
                  </dd>
                </div>
              )}
              <div>
                <dt>来源</dt>
                <dd>
                  <code>{oneLine(pin.repo)}</code>
                </dd>
              </div>
              <div>
                <dt>跟哪个分支</dt>
                <dd>{pin.branch ? oneLine(pin.branch) : "来源的默认分支"}</dd>
              </div>
              {pin.subdir !== "." && (
                <div>
                  <dt>里面的文件夹</dt>
                  <dd>
                    <code>{oneLine(pin.subdir)}</code>
                  </dd>
                </div>
              )}
              <div>
                <dt>版本</dt>
                <dd>
                  提交 <Commit id={pin.commit} />
                </dd>
              </div>
              <div>
                <dt>许可</dt>
                <dd>
                  {pin.license === "UNKNOWN"
                    ? "来源没有写明"
                    : oneLine(pin.license)}
                </dd>
              </div>
            </dl>
          </li>
        ))}
      </ul>
      {lookable === "ready" ? (
        <form
          className="library-look"
          onSubmit={(e) => {
            e.preventDefault();
            if (!busy) void look();
          }}
        >
          <label className="library-field">
            <span>看哪个分支</span>
            <input
              value={branch}
              disabled={busy}
              spellCheck={false}
              autoCapitalize="off"
              placeholder="不填就看来源的默认分支"
              onChange={(e) => setBranch(e.target.value)}
            />
          </label>
          <button type="submit" disabled={busy}>
            {asking ? "正在从来源拉取…" : "看有没有新版本"}
          </button>
        </form>
      ) : (
        <p className="muted">
          {lookable === "off"
            ? "看新版本要联网和读本机配置，这个网页没有开启。请到 App 里看，或者重启 Continuo Web 并加上 --allow-admin --allow-network。"
            : "看新版本的功能尚未提供。"}
        </p>
      )}
      {lookable === "ready" && (
        <p className="muted">
          只拉到隔离的地方比较，不改知识库。换了分支的，确认更新以后会记下来，下次不用再填。
        </p>
      )}
      {asking && <p role="status">正在从来源拉取，慢的时候要几分钟。{SAFE}</p>}
      {found?.error !== undefined && (
        <Unreachable
          error={found.error}
          branch={found.branch && where(found.branch)}
          retry={() => void look()}
        />
      )}
      {update?.unchanged && (
        <p role="status">
          来源的{where(found!.branch)}上没有新内容，库里已经是这一版。
        </p>
      )}
      {update && !update.unchanged && (
        <div className="inset library-proposal">
          {sameCommit(update) ? (
            <p>
              <strong>版本没有变。</strong>
            </p>
          ) : (
            <p>
              <strong>来源的{where(found!.branch)}上有不一样的版本：</strong>
              库里是 <Commit id={update.source.from_commit} />
              ，来源上是 <Commit id={update.source.commit} />。
            </p>
          )}
          {found!.branch !== recorded && (
            <p>
              确认以后会记下来：看新版本就跟来源的{where(found!.branch)}
              {recorded !== undefined && `，原来跟的是${where(recorded)}`}。
            </p>
          )}
          {found!.branch && found!.branch !== recorded && <BranchNote />}
          {update.source.binaries.length > 0 && (
            <div>
              <p className="warn-text">
                这一版里有 {update.source.binaries.length}{" "}
                个文件不是文字，这里看不出内容：
              </p>
              <ul className="bullets">
                {update.source.binaries.map((file) => (
                  <li key={file}>
                    <code>{oneLine(file)}</code>
                  </li>
                ))}
              </ul>
            </div>
          )}
          <ImpactView preview={update} />
          <Unfinished acting={acting} />
          <div className="actions">
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                acting.clear();
                setFound(null);
              }}
            >
              不更新
            </button>
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void store(update)}
            >
              {acting.busy
                ? "正在处理…"
                : sameCommit(update)
                  ? "以后跟这个分支"
                  : "更新到这一版"}
            </button>
          </div>
        </div>
      )}
      {done && <Receipt done={done} onClose={() => setDone(null)} />}
    </Panel>
  );
}

/** The source gave no version. Whatever the reason, what is stored is not affected. */
function Unreachable({
  error,
  branch,
  retry,
}: {
  error: unknown;
  /** Empty for the default branch. */
  branch: string;
  retry: () => void;
}) {
  const code = error instanceof ServiceError ? error.code : "";
  const said = {
    git_failed: [
      "拉不到来源",
      branch
        ? `可能是网络不通、没有访问权限，或者来源没有${branch}。`
        : "可能是网络不通、没有访问权限，或者来源已经不在了。",
    ],
    not_found: [
      "来源上没有这个技能了",
      "它可能在那边改名、移走或删掉了，这一版没法用来更新。",
    ],
  }[code];
  if (!said)
    return (
      <div>
        <ErrorNotice error={error} retry={retry} />
        <p className="muted">{SAFE}</p>
      </div>
    );
  return (
    <div className="notice" role="alert">
      <strong>{said[0]}</strong>
      <p>
        {said[1]}
        {SAFE}
      </p>
      <details>
        <summary>排查信息</summary>
        <pre>{visible(`${(error as ServiceError).message} (${code})`)}</pre>
      </details>
      <button type="button" onClick={retry}>
        再试一次
      </button>
    </div>
  );
}
