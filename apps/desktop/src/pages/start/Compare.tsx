import { visible } from "../../common";
import type { Difference, Item } from "../../onboarding/types";

const OMITTED: Record<NonNullable<Difference["omitted"]>, string> = {
  encrypted: "库里的这一份整份加密了，没法比对。",
  third_party: "库里的这一份是别人写的技能，没有比对。",
  deleted: "以前从库里删掉过同名的，这个名字不能再用。",
  secret: "里面有像密钥的文字，不显示。",
  binary: "不是文字，没法并排显示。",
  large: "太大，没法并排显示。",
  permission: "内容一样，只有「可执行」的标记不同。",
  setting: "这一项设置不一样。连接的设置里可能有密钥，所以不显示内容。",
};

function Side({ title, text }: { title: string; text: string | null }) {
  return (
    <figure className="tight">
      <figcaption className="sub small">{title}</figcaption>
      {text === null ? (
        <p className="sub">没有这个文件</p>
      ) : (
        <pre tabIndex={0}>{visible(text)}</pre>
      )}
    </figure>
  );
}
/** 同名、内容不一样的两份，并排看。哪一份都不会盖掉另一份。 */
export const Both = ({ id, items }: { id: string; items: Difference[] }) => (
  <section className="block" aria-label={`${id} 的两份内容`}>
    {items.map(({ path, library, found, omitted }) => (
      <div key={path} className="tight">
        {path && <code className="small">{path}</code>}
        {omitted ? (
          <p className="sub">{OMITTED[omitted] ?? "没有比对。"}</p>
        ) : (
          <div className="sides">
            <Side title="库里的" text={library} />
            <Side title="这台电脑上的" text={found} />
          </div>
        )}
      </div>
    ))}
  </section>
);
/** 加引号会改的那一行，改前和改后。 */
export function Quoted({ item: { id, quote } }: { item: Item }) {
  if (!quote?.before || !quote.after) return null;
  return (
    <div className="sides" role="group" aria-label={`${id} 改前改后`}>
      <Side title="改前" text={quote.before} />
      <Side title="改后" text={quote.after} />
    </div>
  );
}
