import { useState } from "react";
import { MarkdownEditor, Panel, useDraft } from "../common";
import { useActing, type Done } from "./acting";
import { Proposal } from "./Proposal";
import type { Row, Written } from "./types";
import { validId } from "./words";

/** A new text or skill. It reaches nobody until it is put into a set, which comes next. */
export function NewEntry({
  entries,
  when,
  reread,
  onCancel,
  onDone,
}: {
  entries: Row[];
  when: string;
  reread: () => void;
  onCancel: () => void;
  onDone: (done: Done, kind: "note" | "skill", id: string) => void;
}) {
  const [kind, setKind] = useState<"note" | "skill">("note");
  const [title, setTitle] = useState("");
  const [id, setId] = useState("");
  const [body, setBody] = useState("");
  const acting = useActing(reread);
  useDraft(!!(title || id || body), "新条目");

  const taken = entries.some((e) => e.kind === kind && e.id === id);
  const problem =
    id && !validId(id)
      ? "编号只能用小写字母、数字和短横线，字母开头，最多 64 个字。"
      : taken
        ? "已经有这个编号了，换一个。"
        : "";
  // A JSON string is a YAML string too.
  const settings =
    kind === "note"
      ? `title: ${JSON.stringify(title.trim())}`
      : `name: ${id}\ndescription: ${JSON.stringify(title.trim())}`;
  const write = {
    kind,
    id,
    content: `---\n${settings}\n---\n${body.replace(/\n*$/, "\n")}`,
  };
  const complete = !!(title.trim() && id && !problem && body.trim());
  return (
    <Panel title="新建">
      <Proposal
        edit={complete ? { action: "write", ...write } : null}
        when={when}
        delay={500}
        acting={acting}
        confirm="存进知识库"
        onCancel={onCancel}
        onConfirm={async (preview) => {
          const outcome = await acting.run<Written>("library.write", {
            ...write,
            plan: preview.plan,
          });
          if (outcome.status === "done")
            onDone(
              {
                what: `新建好了。要让 agent 读到它，再到「用在哪」里放进组合`,
                written: outcome.data,
                preview,
              },
              kind,
              id,
            );
        }}
      >
        <div className="library-form">
          <label className="library-field">
            <span>种类</span>
            <select
              value={kind}
              disabled={acting.busy}
              onChange={(e) => setKind(e.target.value as "note" | "skill")}
            >
              <option value="note">文字：规矩、资料、模板</option>
              <option value="skill">技能：一件事怎么做</option>
            </select>
          </label>
          <label className="library-field">
            <span>{kind === "note" ? "标题" : "什么时候用这个技能"}</span>
            <input
              value={title}
              disabled={acting.busy}
              onChange={(e) => setTitle(e.target.value)}
            />
          </label>
          <label className="library-field">
            <span>编号（英文，用作文件名）</span>
            <input
              value={id}
              disabled={acting.busy}
              spellCheck={false}
              autoCapitalize="off"
              placeholder="例如 daily-rules"
              onChange={(e) => setId(e.target.value.trim())}
            />
          </label>
        </div>
        {problem && <p className="warn-text">{problem}</p>}
        <MarkdownEditor
          label="新条目的正文"
          value={body}
          disabled={acting.busy}
          onChange={setBody}
        />
        {!complete && !problem && (
          <p className="muted">
            三项都填好以后，这里会显示存进去的影响。删除过的编号不能再用。
          </p>
        )}
      </Proposal>
    </Panel>
  );
}
