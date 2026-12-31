import { Listed, useLocalAction, useShell } from "../common";
import type { Progress, Update } from "../pages/start/progress";
import { Ended, Needs, ReadFirst } from "./steps";
import { useChange } from "../pages/start/turns";
import type { SyncRun } from "../pages/start/types";

/**
 * The library moved on, but the copy this machine uses did not: one sync finishes it. What that
 * leaves to the person stays in the record, because the next step may open right after it.
 */
export function CatchUp({
  progress: { byHand },
  update,
}: {
  progress: Progress;
  update: Update;
}) {
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  if (!sync) return null;
  if (sync.checkout === sync.head)
    return byHand.length ? (
      <div className="notice" role="status">
        <p>同步好了。</p>
        <Listed title="还要你自己做" items={byHand} />
      </div>
    ) : null;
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
              onClick={() =>
                void change.go(
                  () => run<SyncRun>("sync.run"),
                  ({ apply }) =>
                    update((old) => ({
                      byHand: [
                        ...new Set([
                          ...old.byHand,
                          ...(apply?.manual_steps ?? []),
                        ]),
                      ],
                    })),
                )
              }
            >
              同步
            </button>
          </div>
        </ReadFirst>
      </div>
    </Needs>
  );
}
