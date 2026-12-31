import { agentName, PathText } from "../../common";
import { Fold } from "../../design";
import { agentNames, COMMON, KINDS } from "../../onboarding/labels";
import type { Existing } from "../../onboarding/types";
import { useText } from "./model";

/** 库里已经有的：列出来免得找，不能再勾。 */
export function Held({
  items,
  written,
}: {
  items: Existing[];
  /** 本来就是 Continuo 从库里写出去的文件。 */
  written: string[];
}) {
  if (!items.length && !written.length) return null;
  return (
    <section className="block" aria-label="库里已经有的">
      <Fold title={`${items.length + written.length} 处库里已经有，不会再收`}>
        <ul className="block">
          {items.map((item) => (
            <Row
              key={`${item.kind}/${item.id}/${item.sources[0].agent}/${item.sources[0].source.path}`}
              item={item}
            />
          ))}
          {written.length > 0 && (
            <li className="tight">
              <span>{written.length} 处是 Continuo 从库里写出去的</span>
              {written.map((path) => (
                <span key={path} className="sub">
                  <PathText path={path} />
                </span>
              ))}
            </li>
          )}
        </ul>
      </Fold>
    </section>
  );
}

function Row({
  item: { id, found_as, kind, sources, compared, sets },
}: {
  item: Existing;
}) {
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
    <li className="tight" aria-label={id}>
      <span className="wrap">
        <span className="firm">{id}</span>{" "}
        <span className="sub">
          {KINDS[kind]} ·{" "}
          {sets.length
            ? sets
                .map(
                  ({ set, only }) =>
                    `${useText(set)}${only.length ? `，只给 ${agentNames(only)}` : ""}`,
                )
                .join("；")
            : "还没有给谁用"}
        </span>
      </span>
      {found_as !== id && (
        <span className="sub">这台电脑上叫「{found_as}」，内容一样</span>
      )}
      {compared === "except_secrets" && (
        <span className="sub">设置一样，密钥没有比对</span>
      )}
      {compared === "name_only" && (
        <span className="sub">
          只比了名字，没有去读链接那头。要换版本，到「技能」里看它的来源
        </span>
      )}
      {sets.length > 0 && without.length > 0 && (
        <span className="mark">
          {agentNames(without)}{" "}
          现在读不到库里这一份。想给它用，到这一条的「给谁用」里加上
        </span>
      )}
      <ul className="sub small" aria-label={`${id} 的来源`}>
        {sources.map((s, index) => (
          <li key={index}>
            {agentName(s.agent)}
            {s.profile && ` · ${s.profile}`} <PathText path={s.source.path} />
          </li>
        ))}
      </ul>
    </li>
  );
}
