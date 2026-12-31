import {
  ErrorNotice,
  oneLine,
  outcomeUnknown,
  PathText,
  ServiceError,
  Unknown,
} from "../../common";
import { Button, Reused } from "../../design";
import type { Encrypted } from "../../common/entry/types";
import type { Saving } from "./saving";

/** 没做成时，在出错的地方说清楚。取消的不说。 */
export function Trouble({ saving }: { saving: Saving }) {
  const { trouble } = saving;
  if (!trouble) return null;
  if (trouble.kind === "elsewhere")
    return (
      <Reused role="status">
        <div className="notice">
          <p>
            还没有做改动。在 App 或终端里确认完，这里会自己更新。没更新就按 ⌘R
            重新读一遍。
          </p>
          <Button onClick={saving.clear}>知道了</Button>
        </div>
      </Reused>
    );
  const { error } = trouble;
  return (
    <Reused>
      {outcomeUnknown(error) ? (
        <Unknown error={error} />
      ) : (
        <ErrorNotice error={error} />
      )}
      {error instanceof ServiceError && <WhoCanRead of={error.details} />}
      <p className="sub">已经重新读过，以现在显示的为准。</p>
    </Reused>
  );
}

const LEFT: Record<string, string> = {
  edited: "确认以后它变了，所以没有动",
  denied: "没有权限改它",
};
/** 加密以后，原来别的账户也能读的那些文件怎么样了。 */
export function WhoCanRead({ of }: { of: Encrypted }) {
  const { tightened = [], not_tightened: open = [] } = of;
  return (
    <>
      {tightened.length > 0 && (
        <div>
          <p>这些文件改成只有你的账户能读了：</p>
          <ul className="bullets" aria-label="改成只有你能读的文件">
            {tightened.map((path) => (
              <li key={path}>
                <PathText path={path} />
              </li>
            ))}
          </ul>
        </div>
      )}
      {open.length > 0 && (
        <div>
          <p className="mark">
            这些文件别的账户还能读。处理完原因，再写进去一次，就会改成只有你的账户能读：
          </p>
          <ul className="bullets" aria-label="别的账户还能读的文件">
            {open.map(({ path, reason, why }) => (
              <li key={path}>
                <PathText path={path} />{" "}
                <span className="sub">
                  {why ? oneLine(why) : (LEFT[reason] ?? "没有成功")}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </>
  );
}
