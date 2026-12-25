import { Said } from "../common";

/** What core says of an entry the library had before, word for word. */
const STILL =
  "历史里的明文仍然看得到，这台电脑和私有仓的 Git 历史里都有。Continuo 的备份里也还有，满 30 天清掉，接管时留的备份不会自动删；本机清单里记着正在用的和能撤回的版本。这两处只有这个账户能读。agent 的文件里照旧是明文，它们要读。";
const CLEARED = "库工作目录里的原文和等你决定的那份，加密成功后马上清掉";
const NOT_CLEARED =
  /^库工作目录里的原文或者等你决定的那份，这次没清掉（(.+)），下一次同步成功后才没有$/s;

/**
 * Where the plain text of an encrypted entry still is, who can read it there, and what goes at
 * once. Anything core says in other words is shown as it says it, sentence by sentence.
 */
export function StillPlain({ text, done }: { text: string; done?: boolean }) {
  const rest = text.startsWith(STILL) ? text.slice(STILL.length) : null;
  const why = rest && NOT_CLEARED.exec(rest)?.[1];
  if (rest !== CLEARED && !why)
    return (
      <ul className="bullets warn-text">
        {text
          .split(/(?<=。)/)
          .filter(Boolean)
          .map((sentence) => (
            <li key={sentence}>
              <Said text={sentence} />
            </li>
          ))}
      </ul>
    );
  return (
    <>
      <div>
        <p className="warn-text">这些地方还有以前的明文：</p>
        <ul className="bullets" aria-label="还有明文的地方">
          <li>
            <strong>Git 历史</strong>
            ：这台电脑和私有仓里都有，能打开私有仓的人都看得到。
          </li>
          <li>
            <strong>Continuo 的备份</strong>
            ：满 30 天清掉，接管时留的不会自动删；只有你的账户能读。
          </li>
          <li>
            <strong>本机清单</strong>
            ：记着正在用的和能撤回的版本，只有你的账户能读。
          </li>
          <li>
            <strong>agent 自己的文件</strong>：它们要读，所以照旧是明文。
          </li>
        </ul>
      </div>
      {why ? (
        <p className="warn-text">
          知识库文件夹里的原文，或者等你决定的那份，这次没清掉：
          <Said text={why} />
          。下一次同步成功后才没有。
        </p>
      ) : (
        <p>
          知识库文件夹里的原文和等你决定的那份，
          {done ? "已经清掉了。" : "加密成功后马上清掉。"}
        </p>
      )}
    </>
  );
}
