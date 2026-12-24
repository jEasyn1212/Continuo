import { Said } from "./plain";

/** Agents nothing is written for that read a file with a secret all the same (`secret.list`). */
export function ReadsAlong({
  use,
}: {
  use?: { beside?: string[]; newcomers?: string[] };
}) {
  const newcomers = use?.newcomers ?? [];
  const known = (use?.beside ?? []).filter((who) => !newcomers.includes(who));
  return (
    <>
      {newcomers.map((who) => (
        <small key={who} className="warn-text">
          放行以后多了一个读得到密钥的：
          <Said text={who} />
          。重新放行就是同意它读；不同意，先去掉那个链接
        </small>
      ))}
      {known.map((who) => (
        <small key={who}>
          Continuo 现在不写它，但它也读得到这个文件：
          <Said text={who} />
        </small>
      ))}
    </>
  );
}
