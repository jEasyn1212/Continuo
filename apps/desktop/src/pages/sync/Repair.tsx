import { useState, type ReactNode } from "react";
import {
  call,
  patient,
  ServiceError,
  useShell,
  ErrorNotice,
  mergedText,
  describeError,
  visible,
  Said,
  useDraft,
} from "../../common";
import { PathText, More, Reused } from "../../design";
import { to, useGo } from "../../shell/route";
import { Can, useChange, Outcome, type Change } from "../../sync/change";
import {
  findingsOf,
  ruleText,
  useEntryName,
  type Finding,
  type Status,
  type RepairAction,
  type Unfinished,
  type Settled,
} from "../../sync/model";
import { Slips, NotSkipped } from "../../sync/history";
import { settledText } from "../../sync/runText";

/** 刷新失败时停用旧状态上的操作，重读成功后还要能接着填地址和要带回的文件。 */
export function StatusArea({
  status,
  children,
}: {
  status: Status | null;
  children: (status: Status) => ReactNode;
}) {
  const [last, setLast] = useState(status);
  if (status && last !== status) setLast(status);
  const current = status ?? last;
  return current && <div hidden={!status}>{children(current)}</div>;
}

export const checkOnly = (sync: Change) =>
  sync.change(
    () =>
      call("sync.check").then(
        (data) => ({ status: "done" as const, data }),
        (error: unknown) => ({ status: "failed" as const, error }),
      ),
    "检查通过，没有不该进仓库的内容。",
  );

/**
 * While merging, the service only says that something was refused, because names in a fetched
 * history may themselves hold secrets. The check of this machine's own content names the files.
 */
export async function located(error: unknown): Promise<unknown> {
  if (
    !(error instanceof ServiceError) ||
    error.code !== "scan_rejected" ||
    error.details.reason ||
    findingsOf(error).length
  )
    return error;
  try {
    await patient(() => call("sync.check"));
  } catch (found) {
    return findingsOf(found).length ? found : error;
  }
  return new ServiceError(
    error.code,
    error.message,
    { from: "remote" },
    error.method,
  );
}
interface Stop {
  error: unknown;
}
export function Stopped(stop: Stop) {
  const settled =
    stop.error instanceof ServiceError && stop.error.details.settled;
  return (
    <>
      {settled && <p>{settledText(settled as Settled)}</p>}
      <Reason {...stop} />
    </>
  );
}

/** Why a check or a sync stopped: which entry, and what to do about it. */
function Reason({ error }: Stop) {
  const go = useGo();
  const details = error instanceof ServiceError ? error.details : {};
  const code = error instanceof ServiceError ? error.code : "";
  const findings = findingsOf(error);
  if (Array.isArray(details.slips))
    return <Slips error={error as ServiceError} />;
  if (Array.isArray(details.refused))
    return <NotSkipped error={error as ServiceError} />;
  if (findings.length)
    return (
      <div className="notice error" role="alert">
        <strong>有内容不该进仓库，已经拦下，没有推送</strong>
        {details.reason === "note_head" && (
          <p>
            <Said text={(error as Error).message} />。
          </p>
        )}
        <Findings findings={findings} />
        <p>处理完后，点「只检查，不推送」再看一次。</p>
      </div>
    );
  if (code === "scan_rejected" && details.from === "remote")
    return (
      <div className="notice error" role="alert">
        <strong>从私有仓库取回来的内容没有通过检查，没有合进来</strong>
        <p>
          这台电脑上的内容没有问题，问题在别的电脑推上去的改动里。到最近推送过的那台电脑上打开这个页面，点「只检查，不推送」，看是哪个文件。
        </p>
      </div>
    );
  const drafts = Array.isArray(details.drafts)
    ? (details.drafts as string[])
    : [];
  if (drafts.length)
    return (
      <div className="notice error" role="alert">
        <strong>你在知识库文件夹里没存好的改动，和取回来的内容撞上了</strong>
        <ul>
          {drafts.map((draft) => (
            <li key={draft}>
              <EntryText entry={draft} />
            </li>
          ))}
        </ul>
        <p>先把你的改动另存一份，在原来的编辑器里改回去，同步完再改一次。</p>
      </div>
    );
  if (Array.isArray(details.conflicts) && details.conflicts.length)
    return (
      <div className="notice error" role="alert">
        <strong>
          有 {details.conflicts.length} 项两边都改了，同步先停在这里
        </strong>
        <p>
          这次取回的改动还没有合进来，也没有推送。逐项选好留哪一边就能继续。
        </p>
        <button type="button" onClick={() => void go(to("todo"))}>
          去选
        </button>
      </div>
    );
  if (
    details.reason === "recipient_confirmation" ||
    details.reason === "not_recipient"
  )
    return (
      <div className="notice error" role="alert">
        <strong>
          {details.reason === "not_recipient"
            ? "这台电脑还不能解开密钥，同步先停下"
            : "能解开密钥的设备名单变了，要你先核对"}
        </strong>
        <p>
          本机的改动都还在。
          {details.reason === "not_recipient" ? "加入" : "核对"}
          之后再同步一次就行。
        </p>
        <button
          type="button"
          onClick={() =>
            void go(
              details.reason === "not_recipient"
                ? to("settings", "computers")
                : to("todo"),
            )
          }
        >
          {details.reason === "not_recipient" ? "去加入" : "去核对"}
        </button>
      </div>
    );
  // The part that did happen comes first: the reason alone would read as if nothing had.
  const { publication, sent } = details;
  const { detail } = describeError(error);
  const merged = mergedText(details);
  if (publication === "published")
    return (
      <div className="notice error" role="alert">
        <strong>
          已经推到私有仓库{sent ? `，推了 ${sent} 次提交` : ""}
          ，但本机没能记下来
        </strong>
        <p>
          {merged}
          不用重新推送。先按排查信息里的原因处理，再同步一次就会补记，在那之前页面上没推的次数会偏多。
        </p>
        <details>
          <summary>排查信息</summary>
          <pre>{detail}</pre>
        </details>
      </div>
    );
  if (code === "cancelled" && publication === "not_published")
    return (
      <div className="notice error" role="alert">
        <strong>已取消，没有推送</strong>
        <p>{merged}本机的改动都还在，需要时再同步一次。</p>
      </div>
    );
  return (
    <>
      <ErrorNotice error={error} />
      {code === "push_rejected" && (
        <p className="muted">
          本机的改动都还在。再同步一次还是这样的话，可能是私有仓库的历史被人改写或换掉了，先去
          GitHub 上确认，不要强行推送。
        </p>
      )}
      {code !== "push_rejected" &&
        (code === "git_failed" || publication === "not_published") && (
          <p className="muted">没有推送上去，本机的改动都还在。</p>
        )}
      {merged && <p className="muted">{merged}</p>}
    </>
  );
}

/** The entry a file of the library belongs to: `skills/x/SKILL.md` → `skills/x`. */
const entryOf = (path: string) => {
  const [layer, name] = path.split("/");
  return name ? `${layer}/${name.replace(/\.(md|toml)(\.age)?$/, "")}` : path;
};
export function address(path: string) {
  const [layer, id] = entryOf(path).split("/");
  if (!id) return;
  if (layer === "notes") return to("prompts", id);
  if (layer === "skills") return to("skills", id);
  if (layer === "mcp") return to("connections", id);
}
function EntryText({ entry }: { entry: string }) {
  const { name, layer } = useEntryName()(entry);
  return (
    <>
      {layer && <span className="muted">{layer} </span>}
      <strong>{name}</strong>
    </>
  );
}
function Findings({ findings }: { findings: Finding[] }) {
  return (
    <ul className="sync-findings">
      {findings.map(({ path, rule, commit }, index) => {
        const [what, fix] = ruleText(rule);
        const message = path === "(commit message)";
        return (
          <li key={index}>
            <p>
              {message ? (
                <strong>一次提交的说明文字</strong>
              ) : (
                <EntryText entry={entryOf(path)} />
              )}
              ：{what}。
            </p>
            {!message && <PathText path={path} />}{" "}
            {address(path) && !commit && (
              <a className="link" href={address(path)}>
                打开这一条
              </a>
            )}
            <p>
              {commit
                ? "它已经存进还没推送的历史里，光改文件不够，要用下面的「从私有仓库重建」。"
                : fix.replace("设备与密钥", "设置 › 密钥")}
            </p>
          </li>
        );
      })}
    </ul>
  );
}

const REPAIRS: Record<
  "review_main" | "resume_import" | "normalize_paths" | "skip_history",
  { title: string; what: string; button: string; done: string }
> = {
  review_main: {
    title: "有改动不是 Continuo 存的",
    what: "本机的知识库里有提交来路不明，可能是你直接用 Git 改过。继续的话，会先检查这些内容，通过后当成正常改动收下。",
    button: "检查并收下",
    done: "收下了。再点一次「立即同步」。",
  },
  resume_import: {
    title: "上次只收进来了一部分",
    what: "内容已经存进知识库，但本机这边没有收尾，所以同步先停着。用同样的选项再收进来一次，就会接着做完。如果对不上，先点「核对上一次」，它会退回到能接着做的状态。",
    button: "核对上一次",
    done: "核对好了。现在用同样的选项再收进来一次，就会接着做完。",
  },
  normalize_paths: {
    title: "有文件名在别的系统上会对不上",
    what: "文件名里的字有两种存法，换台电脑可能认不出来。继续的话，会把它们改成统一的存法，并在本机留一份备份；内容不变。",
    button: "统一文件名",
    done: "文件名改好了。再点一次「立即同步」。",
  },
  skip_history: {
    title: "历史里有写坏过、已经改好的内容",
    what: "确认以后，这台电脑同步时跳过列出来的那几处，别的照样检查。不改写仓库的历史，本机的内容也不变。以后又出现新的，或者有人改写了仓库的历史，会重新问你。别的电脑要各自确认一次。",
    button: "跳过这几处",
    done: "记下了。再点一次「立即同步」。",
  },
};

/** Repairs that throw nothing of this machine away: there is nothing to give up instead. */
const GIVES_UP = (action: RepairAction | null) =>
  action !== "normalize_paths" && action !== "skip_history";

/** What a person can do about an operation whose push was interrupted, by why it waits. */
const UNFINISHED: Record<
  "built_on" | "taken_back" | "replaced" | "open",
  { title: (title: string) => string; what: string }
> = {
  open: {
    title: (title) => `上次的「${title}」还不知道有没有推上去`,
    what: "联网后点「立即同步」，会先核对它，没推上去的接着推。不想做了，可以放弃，回到做它之前。",
  },
  built_on: {
    title: (title) => `上次的「${title}」没有推上去`,
    what: "私有仓库已经有别的改动，它推不上去了，本机后来又在它上面保存过内容。放弃这次操作才能继续：后来保存的内容会留下，这次操作需要的话再做一次。",
  },
  taken_back: {
    title: (title) => `上次的「${title}」推上去过，后来被退回了`,
    what: "有人把私有仓库退回到这次操作之前。先弄清是不是你或你信任的人退回的，再选：放弃这次操作，还是把同样的内容再推一次。",
  },
  replaced: {
    title: (title) => `上次的「${title}」推上去过，现在私有仓库里没有它`,
    what: "私有仓库后来被人换成了别的内容。这台电脑没有收尾，原文和草稿都还在。先弄清是谁改的：放错了就放回去，再同步一次；没放错就放弃这次操作，同步以后需要的话再做一次。",
  },
};

/** Which repair the service asks for; from its status, or from why the last sync stopped. */
function repairOf(status: Status, failure: unknown): RepairAction | null {
  if (status.repair) return status.repair.action;
  if (!(failure instanceof ServiceError)) return null;
  const { code, details } = failure;
  if (details.next === "sync.repair")
    return (details.action as RepairAction | undefined) ?? "review_main";
  // An import that was committed and not finished names its commit and nothing else.
  return code === "blocked" && Object.keys(details).join() === "commit"
    ? "resume_import"
    : null;
}

/** An operation whose push was interrupted: a sync settles it, or the person decides. */
function GiveUp({
  of: { title, stop },
  change,
}: {
  of: Unfinished;
  change: Change;
}) {
  type Done = { kept: number; certain: boolean };
  const text = UNFINISHED[stop ?? "open"];
  return (
    <Can method="sync.repair">
      <div className="inset">
        <h3>{text.title(title)}</h3>
        <p>{text.what}</p>
        <div className="actions">
          <More
            items={[
              {
                text: "放弃这次操作…",
                disabled: change.busy,
                onSelect: () =>
                  void change.change(
                    () =>
                      change.run<Done>("sync.repair", { action: "give_up" }),
                    ({ kept, certain }) =>
                      `放弃了，已经回到「${title}」之前。${kept ? `后来保存的 ${kept} 个文件都留下了。` : ""}${certain ? "" : "还不能确定它有没有推上去，万一已经到了，下次同步会告诉你。"}`,
                  ),
              },
            ]}
          />
          {stop === "taken_back" && (
            <button
              type="button"
              disabled={change.busy}
              onClick={() =>
                void change.change(
                  () =>
                    change.run<{ settled: Settled }>("sync.repair", {
                      action: "publish_again",
                    }),
                  ({ settled }) => settledText(settled),
                )
              }
            >
              再推一次
            </button>
          )}
        </div>
      </div>
    </Can>
  );
}

/** The file with what this machine approved and left unfinished cannot be read. */
function Record({ change }: { change: Change }) {
  type Done = { damaged_copy: string };
  return (
    <Can method="sync.repair">
      <div className="inset">
        <h3>本机的加密和设备记录坏了</h3>
        <p>
          同步、密钥和设备都要用它，所以先停着。重建以后，坏的那份会改名留在原处；没发布的密钥要重新填，能解开密钥的设备要重新核对一次。知识库里的内容不受影响。
        </p>
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () =>
                  change.run<Done>("sync.repair", { action: "rebuild_record" }),
                ({ damaged_copy }) =>
                  `重建好了，坏的那份留着，叫 ${damaged_copy}。再点一次「立即同步」，按提示核对设备。要是停在一份没加密的原文上，说明那次加密其实已经推上去了：核对后把原文挪到别处，再同步一次。`,
              )
            }
          >
            重建这份记录
          </button>
        </div>
      </div>
    </Can>
  );
}

/** Shown only while the service reports something to repair. */
export function Repair({
  status,
  failure,
  repository = false,
  reread,
}: {
  status: Status;
  failure: unknown;
  repository?: boolean;
  reread: () => void;
}) {
  const { openEntry } = useShell();
  const asked = repository ? null : repairOf(status, failure);
  const stuck = findingsOf(failure).filter((finding) => finding.commit);
  const backups = repository ? (status.path_backups ?? []) : [];
  const unfinished = repository ? null : status.publication;
  const change = useChange(reread, [asked, unfinished, stuck, backups]);
  // That a look stopped stays known until the next one.
  const over = change.result?.kind === "done" && !status.repair && !failure;
  const action = over ? null : asked;
  if (!action && !unfinished && !stuck.length && !backups.length)
    return change.result ? <Outcome of={change} /> : null;
  const repair =
    action && action in REPAIRS
      ? REPAIRS[action as keyof typeof REPAIRS]
      : null;
  return (
    <Reused>
      <Outcome of={change} />
      {unfinished && <GiveUp of={unfinished} change={change} />}
      {action === "rebuild_record" && <Record change={change} />}
      {(repair || action === "abandon") && (
        <Can method="sync.repair">
          <div className="inset">
            {repair && (
              <>
                <h3>{repair.title}</h3>
                <p>{repair.what}</p>
              </>
            )}
            {GIVES_UP(action) && (
              <p>
                {repair ? "不想要这些内容，可以放弃" : "可以放弃这些内容"}
                ：它们会移到本机的隔离区，不再使用也不推送；已经推到私有仓库的内容不受影响。
              </p>
            )}
            <div className="actions">
              {GIVES_UP(action) && (
                <More
                  items={[
                    {
                      text: "放弃这些内容…",
                      disabled: change.busy,
                      onSelect: () =>
                        void change.change(
                          () =>
                            change.run("sync.repair", { action: "abandon" }),
                          "已经放弃，那些内容留在本机的隔离区。",
                        ),
                    },
                  ]}
                />
              )}
              {action === "resume_import" && (
                <button type="button" onClick={() => openEntry("import_more")}>
                  再收进来一次
                </button>
              )}
              {repair && (
                <button
                  type="button"
                  className="primary"
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () => change.run("sync.repair", { action }),
                      repair.done,
                    )
                  }
                >
                  {repair.button}
                </button>
              )}
            </div>
          </div>
        </Can>
      )}
      {stuck.length > 0 && (
        <Rebuild
          // Other files, other choices.
          key={stuck.map((finding) => finding.path).join("\n")}
          status={status}
          stuck={stuck}
          change={change}
        />
      )}
      {backups.length > 0 && (
        <Can method="sync.remove_path_backup">
          <h3>统一文件名时留下的备份</h3>
          <p className="muted">确认内容都在之后就可以删掉，只删这份备份。</p>
          <ul className="rows">
            {backups.map((backup) => (
              <li key={backup.commit}>
                <span>
                  <code>{visible(backup.name)}</code>
                </span>
                <button
                  type="button"
                  className="btn sec"
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () =>
                        change.run("sync.remove_path_backup", {
                          commit: backup.commit,
                        }),
                      "备份删掉了。",
                    )
                  }
                >
                  删除备份
                </button>
              </li>
            ))}
          </ul>
        </Can>
      )}
    </Reused>
  );
}

export function Rebuild({
  status,
  stuck,
  change,
}: {
  status: Status;
  stuck: Finding[];
  change: Change;
}) {
  const [text, setText] = useState("");
  useDraft(!!text, "重建时要带回的文件");
  const paths = [
    ...new Set(
      text
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean),
    ),
  ];
  if (status.remote === null)
    return (
      <div className="inset">
        <h3>没推送的历史里有不该进仓库的内容</h3>
        <p>
          还没有成功推送过，所以没有干净的版本可以用来重建，这一版还不能自动处理。内容都还在这台电脑上，也没有推送出去。
        </p>
      </div>
    );
  return (
    <Can method="sync.rebuild">
      <div className="inset">
        <h3>从私有仓库重建</h3>
        <p>
          本机的知识库会回到私有仓库里最后一个干净的版本。还没推送的{" "}
          {status.unpushed}{" "}
          次提交会移到本机的隔离区，不会删除，也不会推送。之后再同步一次，没带回来的文件就会从知识库文件夹里消失。
        </p>
        <label>
          要带回来的文件，每行一个
          <textarea
            disabled={change.busy}
            rows={3}
            spellCheck={false}
            value={text}
            placeholder="notes/例子.md"
            onChange={(event) => setText(event.target.value)}
          />
        </label>
        <p className="muted">
          {paths.length
            ? `会带回 ${paths.length} 个文件，其他没推送的改动都不带回来。`
            : "不填就一个都不带回来。"}
          带回的是最后一次保存进知识库的版本。
          {stuck.length > 0 &&
            "这些文件出过问题，里面还有不该进的内容就不要带："}
          {[...new Set(stuck.map((finding) => visible(finding.path)))].join(
            "、",
          )}
        </p>
        <div className="actions">
          <button
            type="button"
            className="btn sec"
            disabled={change.busy}
            onClick={async () => {
              const result = await change.change(
                () => change.run("sync.rebuild", paths.length ? { paths } : {}),
                "重建好了。再点「立即同步」，知识库文件夹才会换成重建后的内容。",
              );
              if (result?.status === "done") setText("");
            }}
          >
            从私有仓库重建
          </button>
        </div>
      </div>
    </Can>
  );
}
