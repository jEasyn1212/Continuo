import { useState, type ReactNode } from "react";
import {
  outcomeUnknown,
  SYNCS_ITSELF,
  useConnection,
  useLocalAction,
  useShell,
} from "../../common";
import { Button, Field } from "../../design";
import type { Progress, Update } from "../../onboarding/progress";
import { useChange } from "../../onboarding/steps";
import type { LibraryFacts, SyncRun } from "../../onboarding/types";
import { remoteProblem } from "../../onboarding/validate";
import { Lines, saidOf, useMissing } from "./parts";

/** 一行一个要填的字。离开输入框以后才说哪里不对。 */
export function Text({
  label,
  note,
  value,
  onChange,
  wrong,
  placeholder,
  disabled,
}: {
  label: string;
  note?: ReactNode;
  value: string;
  onChange: (value: string) => void;
  wrong: string | null;
  placeholder?: string;
  disabled?: boolean;
}) {
  const [left, setLeft] = useState(!!value);
  const problem = left ? wrong : null;
  return (
    <Field label={label} note={note} wrong={problem}>
      <input
        className="in mono"
        aria-label={label}
        aria-invalid={!!problem}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        spellCheck={false}
        autoCapitalize="off"
        autoComplete="off"
        onChange={(event) => onChange(event.target.value)}
        onBlur={() => {
          setLeft(true);
          onChange(value.trim());
        }}
      />
    </Field>
  );
}

/**
 * 同步之前要看的那几句。App 里看过要记下来，它才会自己同步；`first` 先做这件事，没做成就不往下走。
 */
export function useReadFirst() {
  const { sync } = useShell();
  const { can, connection } = useConnection();
  const run = useLocalAction();
  const change = useChange();
  const lines = sync?.disclosure ?? [];
  const asks =
    lines.length > 0 &&
    connection.mode === "app" &&
    can("sync.acknowledge") === "ready";
  return {
    asks,
    change,
    async first() {
      if (!asks) return true;
      const { status } = await change.go(() =>
        run("sync.acknowledge", { kind: "disclosure" }),
      );
      return status === "done";
    },
    text: lines.length > 0 && (
      <div className="block">
        <Lines title="同步之前先看一下" items={[...lines]} />
        {asks && <p className="sub">{SYNCS_ITSELF}</p>}
      </div>
    ),
    said: saidOf(change, "还没有同步。"),
  };
}

/** 核对仓库地址，再推第一次。放在第 1 步，也放在第 2 步没有仓库就收不了的地方。 */
export function useConnect(progress: Progress, update: Update) {
  const run = useLocalAction();
  const change = useChange();
  const read = useReadFirst();
  const { sync } = useShell();
  const [unapproved, setUnapproved] = useState(false);
  // 最后那句结果说的是哪一下：核对地址，还是推上去。
  const [pushed, setPushed] = useState(false);
  const missing = useMissing(["repo.remote", "sync.run"]);
  const { remote_configured: approved, remote_url: address } = (sync ??
    {}) as LibraryFacts;
  const problem = remoteProblem(progress.remote);
  const other = !!approved && !problem && progress.remote !== address;
  const busy = change.busy || read.change.busy;

  async function push() {
    if (!(await read.first())) return;
    setUnapproved(false);
    setPushed(true);
    await change.go(
      () => run<SyncRun>("sync.run"),
      (result) => setUnapproved(!result.remote),
    );
  }
  async function connect() {
    if (!(await read.first())) return;
    setPushed(false);
    const { status } = await change.go(() =>
      run("repo.remote", { remote: progress.remote }),
    );
    if (status !== "done") return;
    setPushed(true);
    setUnapproved(false);
    await change.go(
      () => run<SyncRun>("sync.run"),
      (result) => setUnapproved(!result.remote),
    );
  }
  const know = read.asks ? "知道了，" : "";
  return {
    busy,
    /** 能点「连上」之前，地址里还有什么不对。 */
    problem: approved ? null : problem,
    body: missing || (
      <>
        <div className="form form-wide">
          <Text
            label="私有仓库"
            note="先在 GitHub 上建一个空的私有仓库，把地址填在这里。这台电脑要已经能用 Git 打开它。能往里推的人和电脑，写的文字同步后会自动进你的 agent，所以只用你自己的。除了密钥，里面都是明文，一定要设成私有"
            placeholder="git@github.com:名字/仓库.git"
            value={progress.remote}
            onChange={(remote) => update({ remote })}
            wrong={problem}
            disabled={busy}
          />
        </div>
        {approved && (
          <p>
            <strong>地址核对过了，只差第一次推上去。</strong>
            {address && (
              <>
                {" "}
                <code className="wrap">{address}</code>
              </>
            )}
          </p>
        )}
        {unapproved && (
          <p className="mark" role="status">
            还没有核对过仓库地址，所以没有东西可推。请先点「连上仓库」。
          </p>
        )}
        {read.text}
      </>
    ),
    said:
      read.said ||
      saidOf(
        change,
        sync?.remote
          ? "私有仓库连上了。"
          : pushed && outcomeUnknown(change.error)
            ? "内容在这台电脑上，第一次推送有没有到仓库还不知道。再推一次是安全的：会先查仓库。"
            : "内容在这台电脑上，还没有推到仓库。用同一个地址再试一次是安全的。",
      ),
    buttons: (kind: "pri" | "sec") =>
      !missing && (
        <>
          {other && (
            <Button disabled={busy} onClick={() => void connect()}>
              换成新填的地址
            </Button>
          )}
          <Button
            kind={kind}
            icon="finger"
            disabled={busy || (!approved && !!problem)}
            onClick={() => void (approved ? push() : connect())}
          >
            {know}
            {approved ? "推上去" : "连上仓库"}
          </Button>
        </>
      ),
  };
}
