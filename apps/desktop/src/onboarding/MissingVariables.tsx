import {
  call,
  ErrorNotice,
  useAgents,
  useConnection,
  useLocalAction,
  useShell,
  VariableForm,
  type Variable,
} from "../common";
import { Ended } from "./steps";
import { useChange, useFresh, useKept } from "../pages/start/turns";

/** What the layout needs from this machine before all of it can be written, set right here. */
export function MissingVariables() {
  const { layout } = useAgents();
  const { sync } = useShell();
  const { can } = useConnection();
  const run = useLocalAction();
  const change = useChange();
  const lacking = layout?.targets.some((t) => t.status.state === "pending");
  const ready = (
    ["layout.vars", "layout.preview_vars", "layout.set_vars"] as const
  ).every((method) => can(method) === "ready");
  const list = useFresh(
    layout && lacking && ready ? `vars@${layout.id}@${sync?.head}` : null,
    () => call<{ vars: Variable[] }>("layout.vars"),
  );
  // What was typed stays while they are read again.
  const vars = useKept(list.data)?.vars;
  if (!lacking || !ready) return null;
  const rows = vars?.filter((v) => v.value === null) ?? [];
  return (
    <section className="inset" aria-label="先填这台电脑的值">
      <h3>先填这台电脑的值</h3>
      <p>
        布局里有几个值要每台电脑自己填，多半是文件夹的位置。填好以后，用到它的
        agent 就能在下面写入。只存在这台电脑上，不会同步。
      </p>
      {list.error ? (
        <ErrorNotice error={list.error} retry={list.reload} />
      ) : !vars ? (
        <p role="status">正在读取要填的值…</p>
      ) : (
        <VariableForm
          rows={rows}
          stamp={sync?.head ?? ""}
          busy={change.busy}
          onSet={(wanted, done) =>
            void change.go(() => run("layout.set_vars", wanted), done)
          }
        />
      )}
      <Ended change={change} now="还没有设好，agent 的文件没有动。" />
    </section>
  );
}
