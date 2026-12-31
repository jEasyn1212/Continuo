import {
  call,
  ErrorNotice,
  useAgents,
  useConnection,
  VariableForm,
  type Variable,
} from "../../common";
import { useChange } from "../../common/machine/change";
import {
  NextStep,
  Outcome,
  WritesOff,
  type Round,
} from "../../common/machine/parts";
import { useKept } from "../../common/entry/reading";
import { Part, Reused, Bones, Setting } from "../../design";

interface Done {
  written: boolean;
  apply: Round | null;
}

/** What the layout leaves to each machine. */
export function Variables({
  round,
  reread,
}: {
  round: string;
  reread: () => void;
}) {
  const { layout } = useAgents();
  const { can } = useConnection();

  const list = useKept(
    layout && can("layout.vars") === "ready" ? layout.id : null,
    round,
    () => call<{ vars: Variable[] }>("layout.vars"),
  );
  const rows = list.data?.vars ?? [];
  const change = useChange(reread, list.data);
  const allowed =
    can("layout.preview_vars") === "ready" &&
    can("layout.set_vars") === "ready";
  return (
    <Part title="这台电脑自己的文件夹" note="每台电脑各填各的，不会同步。">
      {can("layout.vars") !== "ready" ? (
        <p className="sub">这里读不到，请在 App 里查看。</p>
      ) : (
        <>
          {!!list.error && (
            <Reused>
              <ErrorNotice error={list.error} retry={list.reload} />
            </Reused>
          )}
          {!list.data && list.loading && <Bones rows={2} />}
          {list.data && !rows.length && <Setting name="这套配置不用另外填" />}
          <Reused>
            <Outcome change={change} />
            {!!rows.length && (
              <VariableForm
                draftLabel="这台电脑自己的文件夹"
                rows={rows}
                stamp={round}
                busy={change.busy}
                locked={!allowed || !!list.error}
                onLook={change.clear}
                onSet={(wanted, done) =>
                  void change.run<Done>(
                    "layout.set_vars",
                    wanted,
                    ({ apply }) => {
                      done();
                      return (
                        <NextStep
                          title="变量已设好，agent 的文件还没有动"
                          apply={apply}
                        />
                      );
                    },
                  )
                }
              />
            )}
            {!allowed && <WritesOff />}
          </Reused>
        </>
      )}
    </Part>
  );
}
