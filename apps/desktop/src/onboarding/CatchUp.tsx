import { useLocalAction, useShell } from "../common";
import { Ended, Needs, ReadFirst, useChange } from "./steps";

/** The library moved on, but the copy this machine uses did not: one sync finishes it. */
export function CatchUp() {
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  if (!sync || sync.checkout === sync.head) return null;
  return (
    <Needs methods={["sync.run"]}>
      <div className="inset">
        <p>本机用的那一份还不是最新的，先同步一次。</p>
        <Ended change={change} now="本机还没有换到最新的内容。" />
        <ReadFirst>
          <div className="actions">
            <button
              type="button"
              className="primary"
              disabled={change.busy}
              onClick={() => void change.go(() => run("sync.run"))}
            >
              同步
            </button>
          </div>
        </ReadFirst>
      </div>
    </Needs>
  );
}
