import { desktopAvailable, useLocalAction } from "../common";
import { Ended, Needs, Recheck, useChange } from "./steps";

/**
 * `recovery.create`: makes the recovery passphrase on the first machine, asks for it on the
 * next one. It is typed in a terminal; it never passes through this page.
 */
export function RecoveryKey({ first, now }: { first: boolean; now: string }) {
  const run = useLocalAction();
  const change = useChange();
  return (
    <Needs methods={["recovery.create", "device.setup"]}>
      <div className="ob-block">
        <p className="muted">
          {desktopAvailable
            ? "口令只在终端里输入，不会经过这个窗口。点下面的按钮会给出要运行的那一行。"
            : "口令只在终端里输入，不会经过浏览器。点下面的按钮会给出要运行的那一行。"}
          {first && "屏幕上只显示一次，请抄下来，和电脑分开放。"}
        </p>
        <Ended change={change} now={now} />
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
