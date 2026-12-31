import { useState } from "react";
import { describeError, useDraft } from "../../common";
import {
  configsIn,
  useConfigs,
  useRefresh,
  useLibrary,
  useSecrets,
} from "../../data";
import { Head, SaveBar, Strip } from "../../design";
import { useImpact } from "../../common/entry/reading";
import { problems } from "../../common/entry/connection";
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
import { Fields, useForm } from "./Form";

export function NewConnection({
  onDone,
  onStop,
}: {
  onDone: (id: string, after: After) => void;
  onStop: () => void;
}) {
  const { grid, known } = useConfigs(),
    { when } = useRefresh(),
    { connections } = useLibrary();
  const [chosen, setChosen] = useState<Placed | null>(null);
  const placed = chosen ?? placedNew(grid, "mcp");
  const [id, setId] = useState("");
  const values = useForm(),
    { form } = values;
  const keys = useSecrets();
  const taken = (name: string) => connections.some((r) => r.id === name);
  const saving = useSaving(taken(id));
  const dirty = !!(
    id ||
    chosen ||
    form.url ||
    form.command ||
    form.description ||
    form.cwd ||
    form.args.length ||
    form.exclude.length ||
    form.headers.length ||
    form.env.length
  );
  useDraft(dirty, "新连接");
  const wrong = idProblem(id, taken);
  const unready = (form.transport === "http" ? form.headers : form.env).some(
    (p) =>
      p.secret &&
      keys.data?.drafts.includes(p.secret) &&
      !keys.data.published.includes(p.secret) &&
      !keys.data.local_only.includes(p.secret),
  );
  const missing = !id
    ? "起一个英文名"
    : wrong ||
      problems(form)[0] ||
      (unready ? "先发布新密钥，再保存连接。" : "");
  const write = { kind: "mcp", id, content: values.text };
  const impact = useImpact(
    missing || saving.busy ? null : { action: "write", ...write },
    when,
    500,
  );
  const changes = changesOf(grid, { kind: "mcp", sets: [] }, placed);
  const count = grid ? configsIn(grid, placed.given).length : 0;
  async function save() {
    const preview = impact.data;
    if (!known || !impact.fresh || !preview || missing || saving.busy) return;
    const ran = await saving.save([
      async () => ({ write, preview }),
      ...placing("mcp", id, changes),
    ]);
    if (!ran.saved.length) return;
    const after: After = {
      what: "连接建好了",
      saved: ran.saved,
      head: ran.head,
    };
    if (ran.status !== "done")
      after.left = {
        state: "not",
        text: ran.saved.length > 1 ? "只给了一部分配置" : "还没给 agent",
        detail:
          (ran.status === "failed"
            ? describeError(ran.error).title
            : "这一步没有确认") + "。点名字下面那句，再选一次给谁用。",
      };
    onDone(id, after);
  }
  return (
    <>
      <Head
        name={
          <input
            className="name mono"
            autoFocus
            aria-label="英文名"
            placeholder="起一个英文名"
            value={id}
            disabled={saving.busy}
            aria-invalid={!!wrong}
            spellCheck={false}
            onChange={(e) => setId(e.target.value.trim())}
          />
        }
      >
        <WhoDraft
          kind="mcp"
          value={placed}
          onChange={setChosen}
          disabled={saving.busy || !known}
        />
      </Head>
      {wrong && (
        <Strip>
          <p className="mark">{wrong}</p>
        </Strip>
      )}
      <div className="body scroll pad">
        <Fields
          values={values}
          disabled={saving.busy}
          change={values.set}
          error={
            saving.trouble?.kind === "failed"
              ? saving.trouble.error
              : impact.error
          }
        />
        {!!changes.length && (
          <p className="sub mcp-notes">
            先建连接，再给 agent，每一步各确认一次。第二步停下，连接还在。
          </p>
        )}
      </div>
      {(saving.trouble || !!impact.error) && (
        <div className="drawer scroll">
          {!!impact.error && <ImpactState impact={impact} />}
          <Trouble saving={saving} />
        </div>
      )}
      <SaveBar
        dirty
        blocked={missing || (!!impact.error && "先改好上面的问题")}
        pending={!impact.fresh || !known}
        revision={JSON.stringify([
          write,
          [...placed.given].sort(),
          [...placed.others].sort(),
          placed.use,
          placed.when,
        ])}
        saving={saving.busy}
        message={
          !known
            ? "正在读取这台电脑的配置…"
            : count
              ? "建好以后给 " + count + " 份配置"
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
