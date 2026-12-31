import { agentName, PathText } from "../common";
import { agentNames, COMMON, KINDS, setName } from "../pages/start/labels";
import type { Difference, Existing } from "../pages/start/types";

/** What the library has already: listed so nobody looks for it, and never ticked. */
export function Held({
  items,
  written,
}: {
  items: Existing[];
  /** Files Continuo wrote here from the library. */
  written: string[];
}) {
  if (!items.length && !written.length) return null;
  return (
    <section aria-label="已在库里">
      <h3>
        已在库里 <small>{items.length + written.length} 项</small>
      </h3>
      <p className="muted">不会再导一次，也不会改它的分组。</p>
      {items.length > 0 && (
        <ul className="ob-items">
          {items.map((item) => (
            <Row
              key={`${item.kind}/${item.id}/${item.sources[0].agent}/${item.sources[0].source.path}`}
              item={item}
            />
          ))}
        </ul>
      )}
      {written.length > 0 && (
        <details>
          <summary>
            {written.length} 处是 Continuo 从库里写进 agent 的，看是哪些
          </summary>
          {written.map((path) => (
            <PathText key={path} path={path} />
          ))}
        </details>
      )}
    </section>
  );
}

function Row({ item }: { item: Existing }) {
  const { id, found_as, kind, sources, compared, sets } = item;
  const reads = ({ agent, persona }: Existing["sources"][number]) =>
    sets.some(
      ({ set, only }) =>
        (set === COMMON || set === persona) &&
        (!only.length || only.includes(agent)),
    );
  const without = [
    ...new Set(sources.filter((s) => !reads(s)).map((s) => s.agent)),
  ];
  return (
    <li>
      <label className="ob-check">
        <input type="checkbox" checked={false} disabled readOnly />
        <span>
          <strong>{id}</strong>
          <span className="ob-tags">
            <span className="tag">{KINDS[kind]}</span>
            <span className="tag done">已在库里</span>
          </span>
        </span>
      </label>
      <div className="ob-more">
        {found_as !== id && (
          <p className="muted">这台电脑上叫「{found_as}」，内容一样。</p>
        )}
        {compared === "except_secrets" && (
          <p className="muted">设置一样；密钥没有比对。</p>
        )}
        {compared === "name_only" && (
          <p className="muted">
            只比了名字，没有去读链接那头。要换版本，到知识库这一条的「来源和更新」里看。
          </p>
        )}
        <p className="muted">
          {sets.length
            ? sets
                .map(
                  ({ set, only }) =>
                    `${setName(set)}${only.length ? `，只给 ${agentNames(only)}` : ""}`,
                )
                .join("；")
            : "还没有分组在用它。"}
        </p>
        {sets.length > 0 && without.length > 0 && (
          <p className="warn-text">
            {agentNames(without)}{" "}
            现在读不到库里这一份。想给它用，到知识库这一条的「给谁用」里加上。
          </p>
        )}
        <ul className="ob-sources" aria-label={`${id} 的来源`}>
          {sources.map((s, index) => (
            <li key={index}>
              <small>
                来自 {agentName(s.agent)}
                {s.profile && ` · ${s.profile}`}{" "}
                <PathText path={s.source.path} />
              </small>
            </li>
          ))}
        </ul>
      </div>
    </li>
  );
}

const OMITTED: Record<NonNullable<Difference["omitted"]>, string> = {
  encrypted: "库里的这一份整份加密了，没法比对。",
  third_party: "库里的这一份是第三方技能的快照，没有比对。",
  deleted: "以前从库里删掉过同名的，这个名字不能再用。",
  secret: "里面有像密钥的文字，不显示。",
  binary: "不是文字，没法并排显示。",
  large: "太大，没法并排显示。",
  permission: "内容一样，只有「可执行」的标记不同。",
  setting: "这一项设置不一样。连接的设置里可能有密钥，所以不显示内容。",
};

/** Both contents of one name, for the person to compare. Neither replaces the other. */
export function Both({ id, items }: { id: string; items: Difference[] }) {
  return (
    <section className="ob-both" aria-label={`${id} 的两份内容`}>
      {items.map(({ path, library, found, omitted }) => (
        <div key={path}>
          {path && <code>{path}</code>}
          {omitted ? (
            <p className="muted">{OMITTED[omitted] ?? "没有比对。"}</p>
          ) : (
            <div className="ob-sides">
              <Side title="库里的" text={library} />
              <Side title="这台电脑上的" text={found} />
            </div>
          )}
        </div>
      ))}
    </section>
  );
}
export const Side = ({
  title,
  text,
}: {
  title: string;
  text: string | null;
}) => (
  <figure>
    <figcaption>{title}</figcaption>
    {text === null ? (
      <p className="muted">没有这个文件</p>
    ) : (
      <pre tabIndex={0}>{text}</pre>
    )}
  </figure>
);
