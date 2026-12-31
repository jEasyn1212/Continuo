import { createContext, useContext, type ReactNode } from "react";
import { type Method, useConnection, useShell } from "../../common";
import { type Todo, type TodoKind, useRefresh } from "../../data";
import { Button, Reused } from "../../design";
import { useChange as useLocalChange } from "../../common/machine/change";
import { Can, useChange } from "../../common/sync/change";
import { runText } from "../../common/sync/runText";
import type { RunReport } from "../../common/sync/model";

export type Item<K extends TodoKind> = Extract<Todo, { kind: K }>;
export function useDecisions(item?: Todo) {
  const { refresh, when, busy: reading } = useRefresh();
  const { sync } = useShell();
  const change = useChange(refresh, item);
  const local = useLocalChange(refresh, item);
  const busy = reading || change.busy || local.busy;
  const retry = () =>
    change.change(() => change.run<RunReport>("sync.run"), runText);
  return { change, local, busy, refresh, when, retry, sync };
}
export const Desk = createContext<ReturnType<typeof useDecisions> | null>(null);
export const useDesk = () => useContext(Desk)!;

export function Body({
  children,
  wide = false,
}: {
  children: ReactNode;
  wide?: boolean;
}) {
  return (
    <div className="body scroll">
      <div className={wide ? "stack todo-wide" : "stack todo-content"}>
        {children}
      </div>
    </div>
  );
}
export function Actions({
  method,
  note,
  children,
}: {
  method: Method;
  note?: ReactNode;
  children: ReactNode;
}) {
  const { can } = useConnection();
  return (
    <div className="foot-bar todo-actions">
      {can(method) === "ready" ? (
        <>
          <span className="msg">{note}</span>
          {children}
        </>
      ) : (
        <Reused>
          <Can method={method} />
        </Reused>
      )}
    </div>
  );
}
export function Retry() {
  const { retry, busy } = useDesk();
  return (
    <Actions method="sync.run">
      <Button kind="pri" disabled={busy} onClick={retry}>
        处理好了，再同步一次
      </Button>
    </Actions>
  );
}
