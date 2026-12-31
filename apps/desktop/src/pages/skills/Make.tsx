import { useState } from "react";
import { useDraft } from "../../common";
import { useConfigs, useLibrary, useRefresh } from "../../data";
import { Button, Field, Modal } from "../../design";
import { useImpact } from "../../common/entry/reading";
import {
  changesOf,
  idProblem,
  ImpactState,
  notGiven,
  placedNew,
  placing,
  Trouble,
  useSaving,
  WhoFields,
  type After,
  type Placed,
} from "../entry";

/** 自己写一个：先起名、说清楚什么时候用、给谁用，建好就去写步骤。 */
export function Make({
  onClose,
  onDone,
}: {
  onClose: () => void;
  onDone: (id: string, after: After) => void;
}) {
  const { entries } = useLibrary();
  const { grid, known } = useConfigs();
  const { when } = useRefresh();
  const [id, setId] = useState("");
  const [about, setAbout] = useState("");
  const [chosen, setChosen] = useState<Placed | null>(null);
  const placed = chosen ?? placedNew(grid, "skill");
  const taken = (name: string) =>
    entries.some((e) => e.kind === "skill" && e.id === name);
  const wrong = idProblem(id, taken);
  const saving = useSaving(taken(id));
  const { busy } = saving;
  useDraft(!!(id || about || chosen), id ? `「${id}」` : "新的技能");
  const write = {
    kind: "skill",
    id,
    // JSON 的字符串也是合法的 YAML。
    content: `---\nname: ${id}\ndescription: ${JSON.stringify(about.trim())}\n---\n# ${id}\n\n1. \n`,
  };
  const complete = !!id && !wrong && !!about.trim();
  const impact = useImpact(
    complete && !busy ? { action: "write", ...write } : null,
    when,
    400,
  );
  async function save() {
    const preview = impact.data;
    if (!impact.fresh || !preview) return;
    const changes = changesOf(grid, { kind: "skill", sets: [] }, placed);
    const ran = await saving.save([
      async () => ({ write, preview }),
      ...placing("skill", id, changes),
    ]);
    if (!ran.saved.length) return;
    onDone(id, {
      ...{ what: "建好了，写下它的步骤", saved: ran.saved, head: ran.head },
      ...(ran.status !== "done" && { left: notGiven(ran) }),
    });
  }
  return (
    <Modal
      title="写一个新技能"
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={!impact.fresh || !known || busy}
            onClick={() => void save()}
          >
            {busy ? "正在建…" : "建好，去写步骤"}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field
          label="英文名"
          wrong={wrong}
          note="用作文件夹名，删掉过的不能再用"
        >
          <input
            className="in mono"
            data-autofocus
            aria-label="英文名"
            aria-invalid={!!wrong}
            placeholder="weekly-report"
            value={id}
            disabled={busy}
            spellCheck={false}
            autoCapitalize="off"
            onChange={(event) => setId(event.target.value.trim())}
          />
        </Field>
        <Field label="什么时候用" note="agent 靠这句话决定要不要翻开它">
          <input
            className="in"
            aria-label="什么时候用"
            placeholder="写周报，或者要回顾这一周时"
            value={about}
            disabled={busy}
            onChange={(event) => setAbout(event.target.value)}
          />
        </Field>
        <Field label="给谁用">
          <WhoFields
            kind="skill"
            value={placed}
            disabled={busy || !known}
            onChange={setChosen}
          />
        </Field>
      </div>
      {complete && !busy && <ImpactState impact={impact} />}
      <Trouble saving={saving} />
    </Modal>
  );
}
