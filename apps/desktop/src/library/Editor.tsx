import { useLayoutEffect, useState } from "react";
import {
  Fold,
  HelpTip,
  MarkdownEditor,
  useDraft,
  useLeave,
  visible,
} from "../common";
import { refused } from "./connection";
import { ConnectionForm } from "./ConnectionForm";
import { Receipt, Unfinished, useActing, type Done } from "./acting";
import { LiveImpact, impactLine } from "./Impact";
import { useImpact } from "./reading";
import type { Entry, Written } from "./types";
import { join, split } from "./words";

export interface Draft {
  /** The version the draft started from. */
  base: Entry | null;
  text: string;
  dirty: boolean;
  /** Another version appeared while this one was being edited; one of them has to be chosen. */
  theirs: Entry | null;
  edit: (text: string) => void;
  /** Back to the version in the library. */
  reset: () => void;
  keepMine: () => void;
  /** `also`: what else of the entry is different now. `now`: the text, when it was put back. */
  saved: (version: string | null, also?: Partial<Entry>, now?: string) => void;
}
/**
 * The text being edited, against the version it started from. Reading the entry again never
 * overwrites a draft: a version nobody here has seen is put next to it.
 */
export function useText(read: Entry | undefined): Draft {
  const [base, setBase] = useState<Entry | null>(null);
  const [text, setText] = useState("");
  const [theirs, setTheirs] = useState<Entry | null>(null);
  const dirty = !!base && text !== base.content;
  const was = base?.content ?? "";
  const windows = was.includes("\r\n") && !/(^|[^\r])\n/.test(was);
  // Before anything can be clicked or typed: later, this would answer for an older state.
  useLayoutEffect(() => {
    if (!read || typeof read.content !== "string") return;
    const same = read.content === base?.content || read.content === text;
    if (!dirty || same) {
      // Also a save whose answer was lost: the text turns out to be there.
      setBase(read);
      if (!dirty) setText(read.content);
      setTheirs(null);
    } else setTheirs(read);
    // Only a new answer moves the draft, not typing.
  }, [read]);
  return {
    base,
    text,
    dirty,
    theirs,
    // A text area only knows line feeds; a file of Windows lines keeps them.
    edit: (next) => setText(windows ? next.replace(/\r?\n/g, "\r\n") : next),
    reset() {
      const to = theirs ?? base;
      if (!to) return;
      setBase(to);
      setText(to.content ?? "");
      setTheirs(null);
    },
    keepMine() {
      setBase(theirs);
      setTheirs(null);
    },
    saved(version, also, now = text) {
      setText(now);
      setBase(
        (old) =>
          old && {
            ...old,
            ...also,
            content: now,
            version: version ?? old.version,
          },
      );
    },
  };
}

/** Edit one text: the impact follows what is typed, and only a text whose impact is on screen
 * can be saved. */
export function Editor({
  entry,
  draft,
  when,
  gone,
  reread,
}: {
  entry: Entry;
  draft: Draft;
  when: string;
  /** The entry is no longer in the library. */
  gone: boolean;
  reread: () => void;
}) {
  const leave = useLeave();
  const [attempt, setAttempt] = useState<string | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  // Only a form knows what is missing; a text is always complete.
  const [problem, setProblem] = useState("");
  const { base, text, dirty, theirs } = draft;
  // When it became what was written here, `settled` says so.
  const acting = useActing(reread, [theirs?.version]);
  const { kind, id, title } = entry;
  useDraft(dirty, `「${title}」`);
  const impact = useImpact(
    dirty && base && !theirs && !gone && !problem
      ? { action: "write", kind, id, content: text, expected: base.version }
      : null,
    when,
    500,
  );
  const ready = impact.fresh && !acting.busy && !impact.data?.unchanged;
  const { meta, body } = split(text);
  // The answer was lost, or it was confirmed somewhere else: reading again found the text.
  const settled = acting.result !== null && !dirty && attempt === base?.content;

  async function save() {
    if (!ready || !base || !impact.data) return;
    const preview = impact.data;
    setAttempt(text);
    setDone(null);
    const outcome = await acting.run<Written>("library.write", {
      kind,
      id,
      content: text,
      expected: base.version,
      plan: preview.plan,
    });
    if (outcome.status !== "done") return;
    draft.saved(outcome.data.version);
    setDone({
      what: `「${title}」改好了`,
      written: outcome.data,
      preview,
    });
  }
  function edit(next: string, wrong = "") {
    setDone(null);
    if (acting.busy) return;
    setProblem(wrong);
    draft.edit(next);
  }
  function reset() {
    setProblem("");
    draft.reset();
  }

  return (
    <div
      className="library-editor"
      onKeyDown={(event) => {
        if (!(event.metaKey || event.ctrlKey) || event.key !== "s") return;
        event.preventDefault();
        void save();
      }}
    >
      {kind === "mcp" ? (
        base && (
          <ConnectionForm
            entry={base}
            text={text}
            disabled={acting.busy}
            error={impact.error}
            onChange={edit}
          />
        )
      ) : (
        <>
          <MarkdownEditor
            label={`「${title}」的正文`}
            value={body}
            disabled={acting.busy}
            onChange={(value) => edit(join(text, meta, value))}
          />
          <Fold title="标题和说明" open={!!entry.unreadable}>
            <label className="library-field">
              <span className="muted">
                {kind === "skill"
                  ? "agent 靠 description 决定什么时候用这个技能。name 要和编号一样。"
                  : "每行一项，例如 title: 护栏。description 说明什么时候该读它。"}
              </span>
              <textarea
                aria-label="标题和说明"
                rows={Math.min(10, meta.split("\n").length + 1)}
                value={meta}
                disabled={acting.busy}
                spellCheck={false}
                onChange={(event) => edit(join(text, event.target.value, body))}
              />
            </label>
          </Fold>
        </>
      )}

      {gone && dirty && (
        <div className="notice error" role="alert">
          <strong>这一条已经在别处删除或改名了</strong>
          <p>
            你写的内容还在上面的编辑框里，但不能存回去。需要的话先复制出来，再新建一条。
          </p>
        </div>
      )}
      {theirs && !gone && (
        <Conflict
          what="这一条"
          mine={text}
          theirs={theirs.content ?? ""}
          onMine={draft.keepMine}
          onTheirs={reset}
        />
      )}
      {settled ? (
        <div className="notice" role="status">
          <strong>重新读过了：「{title}」已经存到本机</strong>
          <p>
            没有收到当时的回执。有没有写进
            agent，到「本机应用」页看；有没有推送，到「同步」页看。
          </p>
          <button type="button" onClick={acting.clear}>
            知道了
          </button>
        </div>
      ) : (
        <Unfinished acting={acting} />
      )}
      {done && !dirty && <Receipt done={done} onClose={() => setDone(null)} />}
      {dirty && !theirs && !gone && !problem && (
        <section className="library-live" aria-label="保存后的影响">
          <h3>
            保存后的影响
            <HelpTip label="字数">
              常驻是每次对话都会读的正文，索引是按需内容的提示行。两个数都是这个落点的合计。
            </HelpTip>
          </h3>
          <LiveImpact impact={impact} />
        </section>
      )}
      {dirty && (
        <div className="library-bar">
          <span role="status">
            {acting.busy
              ? "正在保存…"
              : gone
                ? "不能保存：这一条已经不在库里了"
                : theirs
                  ? "先在上面选好留哪一份"
                  : problem || refused(impact.error)
                    ? "还没填好，现在不能保存"
                    : impact.error
                      ? "影响算不出来，现在不能保存"
                      : !impact.fresh
                        ? "还没保存 · 正在算影响，算好就能保存"
                        : `还没保存 · ${impactLine(impact.data!)}`}
          </span>
          <button
            type="button"
            disabled={acting.busy}
            onClick={() => void leave().then((go) => go && reset())}
          >
            放弃修改
          </button>
          <button
            type="button"
            className="primary"
            disabled={!ready}
            onClick={() => void save()}
          >
            保存
          </button>
        </div>
      )}
    </div>
  );
}

export function Conflict({
  what,
  mine,
  theirs,
  onMine,
  onTheirs,
}: {
  what: string;
  mine: string;
  theirs: string;
  onMine: () => void;
  onTheirs: () => void;
}) {
  return (
    <div className="notice error library-conflict" role="alert">
      <strong>你编辑的时候，{what}在别处改过了</strong>
      <p>两份都在下面，没有互相覆盖。选一份继续。</p>
      <div className="library-sides">
        <section aria-label="库里现在的">
          <h3>库里现在的</h3>
          <pre tabIndex={0}>{visible(theirs)}</pre>
          <button type="button" onClick={onTheirs}>
            用这份，放弃我写的
          </button>
        </section>
        <section aria-label="我写的">
          <h3>我写的</h3>
          <pre tabIndex={0}>{visible(mine)}</pre>
          <button type="button" onClick={onMine}>
            留我写的，接着改
          </button>
        </section>
      </div>
      <p className="muted">
        留你写的也不会马上保存：会先按库里现在的版本重新算影响，差异里能看到对方的哪些字会被换掉。
      </p>
    </div>
  );
}
