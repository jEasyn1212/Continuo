import { Said } from "./plain";

/** Agents that read a file with a secret through a link of their own, and what is wrong with a
 * file nothing can be released into (`secret.list`). */
export function ReadsAlong({
  use,
}: {
  use?: { beside?: string[]; newcomers?: string[]; why?: string };
}) {
  const newcomers = use?.newcomers ?? [];
  const known = (use?.beside ?? []).filter((who) => !newcomers.includes(who));
  return (
    <>
      {use?.why && (
        <small className="warn-text">
          现在不能允许：
          <Said text={use.why} />
        </small>
      )}
      {newcomers.map((who) => (
        <small key={who} className="warn-text">
          允许以后多了一个读得到密钥的：
          <Said text={who} />
          。再允许一次就是同意它读；不同意，先去掉那个链接
        </small>
      ))}
      {known.map((who) => (
        <small key={who}>
          还有 agent 也读得到这个文件：
          <Said text={who} />
        </small>
      ))}
    </>
  );
}
