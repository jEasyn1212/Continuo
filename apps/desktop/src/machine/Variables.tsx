import { useRef } from "react";
import {
  call,
  ErrorNotice,
  Panel,
  patient,
  useAgents,
  useConnection,
  useLoad,
  VariableForm,
  type Variable,
} from "../common";
import { useChange } from "../common/machine/change";
import {
  NextStep,
  Outcome,
  WritesOff,
  type Round,
} from "../common/machine/parts";

interface Done {
  written: boolean;
  apply: Round | null;
}

/** What the layout leaves to each machine. */
export function Variables({
  round,
  reread,
}: {
  round: number;
  reread: () => void;
}) {
  const { layout } = useAgents();
  const { can } = useConnection();
  const list = useLoad(
    layout && can("layout.vars") === "ready" ? `${layout.id}#${round}` : null,
    () => patient(() => call<{ vars: Variable[] }>("layout.vars")),
  );
  // What was typed stays while the same layout is read again.
  const last = useRef<{ layout?: string; vars: Variable[] }>({ vars: [] });
  const change = useChange(reread, list.data);
  if (list.data) last.current = { layout: layout?.id, vars: list.data.vars };
  const rows = last.current.layout === layout?.id ? last.current.vars : [];
  if (list.error)
    return (
      <Panel title="布局变量">
        <ErrorNotice error={list.error} retry={list.reload} />
      </Panel>
    );
  if (!rows.length && !change.result) return null;
  const allowed =
    can("layout.preview_vars") === "ready" &&
    can("layout.set_vars") === "ready";

  return (
    <Panel title="布局变量">
      <p className="muted">
        布局里留给每台电脑自己填的值，多半是文件夹的位置。只存在这台电脑上，不会同步。
      </p>
      <Outcome change={change} />
      <VariableForm
        rows={rows}
        stamp={round}
        busy={change.busy}
        locked={!allowed}
        onLook={change.clear}
        onSet={(wanted, done) =>
          void change.run<Done>("layout.set_vars", wanted, ({ apply }) => {
            done();
            return (
              <NextStep
                title="变量已设好，agent 的文件还没有动"
                apply={apply}
              />
            );
          })
        }
      />
      {!allowed && <WritesOff />}
    </Panel>
  );
}
