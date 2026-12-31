import { useState } from "react";
import { describeError, useDraft } from "../../common";
import { configsIn, useConfigs, useLibrary, useRefresh } from "../../data";
import { Head, SaveBar, Strip } from "../../design";
import { useImpact } from "../../library/reading";
import {
  changesOf,
  idProblem,
  ImpactState,
  placedNew,
  placing,
  Trouble,
  useSaving,
  WhoDraft,
  type After,
  type Placed,
} from "../entry";

/** 新建一条：先存进库，再按选的给 agent。第二步没成时，条目还在，说清楚还差一步。 */
export function NewPrompt({
  onDone,
  onStop,
}: {
  onDone: (id: string, after: After) => void;
  onStop: () => void;
}) {
  const { entries } = useLibrary();
  const { grid, known } = useConfigs();
  const { when } = useRefresh();
  const [title, setTitle] = useState("");
  const [id, setId] = useState("");
  const [body, setBody] = useState("");
  /** 没动过就是默认的：给全部，每次都读。 */
  const [chosen, setChosen] = useState<Placed | null>(null);
  const placed = chosen ?? placedNew(grid, "note");
  const taken = (name: string) =>
    entries.some((e) => e.kind === "note" && e.id === name);
  const saving = useSaving(taken(id));
  const { busy } = saving;
  const dirty = !!(title || id || body || chosen);
  useDraft(dirty, title.trim() ? `「${title.trim()}」` : "新的提示词");

  const missing = !title.trim()
    ? "先写标题"
    : !id
      ? "起一个英文名，用作文件名"
      : idProblem(id, taken) || (body.trim() ? "" : "正文还是空的");
  const write = {
    kind: "note",
    id,
    // JSON 的字符串也是合法的 YAML。
    content: `---\ntitle: ${JSON.stringify(title.trim())}\n---\n${body.replace(/\n*$/, "\n")}`,
  };
  const impact = useImpact(
    missing || busy ? null : { action: "write", ...write },
    when,
    500,
  );
  const count = grid ? configsIn(grid, placed.given).length : 0;

  async function save() {
    const preview = impact.data;
    if (!impact.fresh || !preview) return;
    const changes = changesOf(grid, { kind: "note", sets: [] }, placed);
    const ran = await saving.save([
      async () => ({ write, preview }),
      ...placing("note", id, changes),
    ]);
    if (!ran.saved.length) return;
    const after: After = { what: "建好了", saved: ran.saved, head: ran.head };
    if (ran.status !== "done") {
      const { title: why } = describeError(ran.error);
      after.left = {
        state: "not",
        text: "还没给 agent",
        detail: `${ran.status === "failed" ? `${why}。` : "那一步没有确认。"}点名字下面那句，再选一次给谁用。`,
      };
    }
    onDone(id, after);
  }
  const wrong = id && idProblem(id, taken);
  return (
    <>
      <Head
        name={
          <input
            className="name"
            aria-label="标题"
            placeholder="标题"
            autoFocus
            value={title}
            disabled={busy}
            onChange={(event) => setTitle(event.target.value)}
          />
        }
      >
        <WhoDraft
          kind="note"
          value={placed}
          onChange={setChosen}
          disabled={busy || !known}
        />
      </Head>
      <Strip>
        <label className="line grow">
          <span className="sub">英文名</span>
          <input
            className="in mono auto"
            aria-label="英文名"
            aria-invalid={!!wrong}
            placeholder="daily-rules"
            value={id}
            disabled={busy}
            spellCheck={false}
            autoCapitalize="off"
            onChange={(event) => setId(event.target.value.trim())}
          />
          <span className={wrong ? "mark" : "sub"}>
            {wrong || "用作文件名，删掉过的不能再用"}
          </span>
        </label>
      </Strip>
      <div className="body scroll">
        <textarea
          className="write"
          aria-label="正文"
          placeholder="写给 agent 看的，用大白话就行。"
          value={body}
          disabled={busy}
          spellCheck={false}
          onChange={(event) => setBody(event.target.value)}
        />
      </div>
      {(saving.trouble || impact.error !== undefined) && (
        <div className="drawer scroll">
          {impact.error !== undefined && <ImpactState impact={impact} />}
          <Trouble saving={saving} />
        </div>
      )}
      <SaveBar
        dirty
        blocked={
          missing || (impact.error !== undefined && "这样还存不了，原因在上面")
        }
        pending={!impact.fresh || !known}
        saving={busy}
        message={
          count
            ? `建好以后给 ${count} 份配置`
            : placed.others.size
              ? "建好以后只在别的电脑用"
              : "建好以后只存着，不给 agent"
        }
        saveLabel="建好"
        dropLabel="不建了"
        onSave={() => void save()}
        onDrop={onStop}
      />
    </>
  );
}
