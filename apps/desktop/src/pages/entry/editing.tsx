import { useEffect, useState } from "react";
import { useDraft, visible } from "../../common";
import { useRefresh } from "../../data";
import { Button, compareLines, type SaveBar } from "../../design";
import type { Draft } from "../../common/entry/text";
import { useImpact, type Impact } from "../../common/entry/reading";
import type { ComponentProps } from "react";
import { EntryBar } from "./EntryBar";
import { ImpactOf, ImpactState, reachText, refusal } from "./Impact";
import { undoing, useSaving, type After, type Before } from "./saving";
import type { Saving, Write } from "./saving";
import { Trouble } from "./Trouble";

export interface Editing {
  /** 正在存，或者在等确认：这时不能再改。 */
  busy: boolean;
  dirty: boolean;
  /** 两边都改了，先选一份（`<Choose>`）。 */
  torn: boolean;
  impact: Impact;
  saving: Saving;
  after: After | null;
  /** 在这一条上做完了别的（给谁用、改名），也在保存条上说。 */
  say: (after: After) => void;
  gone: boolean;
  problem: string;
  /** 没收到回执，但重读以后发现已经存上了。 */
  settled: boolean;
  text: string;
  was: string;
  /** 这次编辑内容的指纹，供「算完就存」判断内容有没有再变。 */
  revision: string;
  save: () => Promise<void>;
  undo: () => Promise<void>;
  /** 先问一句再放弃。 */
  drop: () => Promise<void>;
}
/**
 * 改一段文字，从写到存：影响跟着写的内容算，算好才能存；存完说到哪了，能撤销；别处也改过就先选一份。
 * 提示词、技能的说明、技能里的一个文件都用它。
 */
export function useEditing({
  draft,
  dirty = draft.dirty,
  edit,
  before,
  gone,
  label,
  problem = "",
  first = null,
  what = "存好了",
  onSaved,
  onDrop,
}: {
  draft: Draft;
  /** 除了文字还能改别的时（文件名、能不能运行），由外面说。 */
  dirty?: boolean;
  /** 照现在的样子存，要写什么。 */
  edit: Omit<Write, "expected">;
  /** 原来的样子，撤销时写回去；新加的文件没有。 */
  before?: Before;
  /** 这一条已经不在库里了。 */
  gone: boolean;
  /** 离开时怎么叫它，例如「护栏」。 */
  label: string;
  /** 还缺什么；写了就存不了。 */
  problem?: string;
  /** 打开时就要说的：刚新建、刚改名。 */
  first?: After | null;
  /** 存完怎么说，例如「加好了」。 */
  what?: string;
  onSaved?: () => void;
  onDrop?: () => void;
}): Editing {
  const { when } = useRefresh();
  const { base, text, theirs } = draft;
  const saving = useSaving([theirs?.version]);
  const leave = useDraft(dirty, label);
  const [attempt, setAttempt] = useState<string | null>(null);
  const [after, setAfter] = useState(first);
  useEffect(() => {
    if (dirty) setAfter(null);
  }, [dirty]);
  const write: Write | null =
    dirty && base && !theirs && !gone && !problem
      ? { ...edit, expected: base.version }
      : null;
  const impact = useImpact(write && { action: "write", ...write }, when, 500);
  const { busy } = saving;
  return {
    busy,
    dirty,
    torn: !!theirs && !gone,
    impact,
    saving,
    // 别处又改过的，撤销会盖掉那次改动。
    after:
      (after?.undo?.some(
        (w) =>
          w.kind === edit.kind &&
          w.id === edit.id &&
          base &&
          w.expected !== base.version,
      ) ?? false)
        ? { ...after!, undo: undefined }
        : after,
    say: setAfter,
    gone,
    problem,
    settled: saving.trouble !== null && !dirty && attempt === base?.content,
    text,
    was: base?.content ?? "",
    revision: JSON.stringify(edit),
    async save() {
      if (!write || !impact.fresh || !impact.data || busy) return;
      if (impact.data.unchanged) return;
      const preview = impact.data;
      setAttempt(text);
      setAfter(null);
      const ran = await saving.save([async () => ({ write, before, preview })]);
      if (ran.status !== "done") return;
      draft.saved(ran.saved[0].written.version);
      onSaved?.();
      setAfter({ what, ...ran });
    },
    async undo() {
      if (!after?.undo) return;
      const ran = await saving.save(undoing(after));
      if (!ran.saved.length) return;
      const left = after.undo.slice(ran.saved.length);
      const own = after.undo.findIndex(
        ({ kind, id }) => kind === edit.kind && id === edit.id,
      );
      if (own in ran.saved)
        draft.saved(
          ran.saved[own].written.version,
          undefined,
          after.undo[own].content,
        );
      setAfter({
        what: left.length ? "只改回去了一部分" : "改回去了",
        saved: ran.saved,
        head: ran.head,
        undo: left.length ? left : undefined,
      });
    },
    async drop() {
      if (!(await leave())) return;
      draft.reset();
      onDrop?.();
    },
  };
}

const plain = (text: string) => visible(text.replaceAll("\r\n", "\n"));

/** 改的时候下面那一条，和它上面要说的：没做成、算不出、不在库里了。 */
export function EditorBar({
  editing,
  code,
  ...bar
}: {
  editing: Editing;
  /** 等宽字的文件。 */
  code?: boolean;
} & Pick<
  ComponentProps<typeof SaveBar>,
  "idle" | "saveLabel" | "dropLabel" | "end"
>) {
  const { impact, saving, dirty, gone, torn, problem, settled } = editing;
  const preview = impact.fresh ? impact.data : undefined;
  const wrong = dirty && !gone && !torn && impact.error !== undefined;
  const blocked = gone
    ? "已经不在库里了，存不回去"
    : torn
      ? "先选留哪一份"
      : problem ||
        (wrong &&
          (refusal(impact.error)
            ? "有一处填得不对，还不能保存"
            : "算不出会改到哪，先存不了")) ||
        (preview?.unchanged && reachText(preview));
  return (
    <>
      {((gone && dirty) || wrong || saving.trouble) && (
        <div className="drawer scroll">
          {gone && dirty && (
            <p role="alert">
              <span className="mark">它已经在别处删掉或改名了。</span>
              你写的还在上面，要留着就先复制出来，再新建一条。
            </p>
          )}
          {wrong && <ImpactState impact={impact} />}
          {settled ? (
            <div className="line" role="status">
              <p className="grow">
                重新读过了，已经存上了。没收到当时的回执，写没写进 agent
                在「Agent」里看，推没推上去在「同步」里看。
              </p>
              <Button onClick={saving.clear}>知道了</Button>
            </div>
          ) : (
            <Trouble saving={saving} />
          )}
        </div>
      )}
      <EntryBar
        {...bar}
        after={editing.after}
        busy={editing.busy}
        dirty={dirty}
        blocked={blocked}
        pending={!preview}
        revision={editing.revision}
        message={
          preview
            ? reachText(preview) +
              (preview.assurance === "owner" ? "，保存时要按指纹" : "")
            : "正在算会写进哪几份…"
        }
        changes={
          dirty
            ? compareLines(plain(editing.was), plain(editing.text))
            : undefined
        }
        code={code}
        more={
          preview && <ImpactOf preview={preview} code={code} library={false} />
        }
        onSave={() => void editing.save()}
        onDrop={() => void editing.drop()}
        onUndo={() => void editing.undo()}
      />
    </>
  );
}

/** 你写的时候别处也改过：两份都摆出来，选一份接着。放在正文的位置上。 */
export function Choose({
  draft,
  code,
  onDrop,
}: {
  draft: Draft;
  code?: boolean;
  onDrop?: () => void;
}) {
  const side = (
    title: string,
    text: string,
    button: string,
    pick: () => void,
  ) => (
    <section aria-label={title}>
      <div className="line">
        <h2 className="h grow">{title}</h2>
        <Button onClick={pick}>{button}</Button>
      </div>
      <pre className={code ? "src scroll" : "src plain scroll"} tabIndex={0}>
        {visible(text)}
      </pre>
    </section>
  );
  return (
    <div className="choose" role="alert">
      <div>
        <p className="strong">你写的时候，它在别处也改过了</p>
        <p className="mid">
          两份都在，谁也没盖掉谁。选一份接着。留你写的也不会马上保存，先让你看会换掉对方的哪几行。
        </p>
      </div>
      <div className="sides">
        {side("库里现在的", draft.theirs?.content ?? "", "用这份", () => {
          draft.reset();
          onDrop?.();
        })}
        {side("我写的", draft.text, "留我写的，接着改", draft.keepMine)}
      </div>
    </div>
  );
}
