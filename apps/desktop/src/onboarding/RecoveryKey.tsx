import { desktopAvailable, outcomeUnknown, useLocalAction } from "../common";
import { Ended, Needs, Recheck } from "./steps";
import { useChange } from "../pages/start/turns";

/**
 * `recovery.create`: makes the recovery passphrase on the first machine, asks for it on the
 * next one. It is typed in the App's own native window or in a terminal, never in this page.
 */
export function RecoveryKey({ first, now }: { first: boolean; now: string }) {
  const run = useLocalAction();
  const change = useChange();
  return (
    <Needs methods={["recovery.create", "device.setup"]}>
      <div className="ob-block">
        <p className="muted">
          {desktopAvailable
            ? "确认以后会弹出一个小窗口，口令在那里输入，不会经过这个页面。"
            : "口令要在 Continuo App 或终端里输入，不会经过浏览器。点下面的按钮会给出要运行的那一行。"}
          {first && "新口令只显示一次，请抄下来，和电脑分开放。"}
        </p>
        <Ended
          change={change}
          now={
            !outcomeUnknown(change.error)
              ? now
              : first
                ? "还看不出恢复口令有没有建好。如果已经显示过口令，先把它留着，到同步页同步一次再看。"
                : "还看不出这台电脑有没有加进去。到同步页同步一次再看。"
          }
        />
        <div className="actions">
          <Recheck />
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() => void change.go(() => run("recovery.create"))}
          >
            {first ? "创建恢复口令" : "用恢复口令加入这台电脑"}
          </button>
        </div>
        <details>
          <summary>提示这台电脑的钥匙串不能用？</summary>
          <div className="ob-block">
            <p className="muted">
              可以改把本机钥匙存成一个只有你能读的文件，再重新做上面那一步。钥匙串能用时不要改。改了以后，「只留在本机」的密钥就不能选了。
            </p>
            <div className="actions">
              <button
                type="button"
                disabled={change.busy}
                onClick={() =>
                  void change.go(() => run("device.setup", { backend: "file" }))
                }
              >
                改存成文件
              </button>
            </div>
          </div>
        </details>
      </div>
    </Needs>
  );
}
