import { Fragment, type ReactNode } from "react";
import {
  agentName,
  ErrorNotice,
  oneLine,
  PathText,
  place,
  useAgents,
  type Instance,
} from "../../common";
import { AgentMark, Bones, Button, Reused, Table } from "../../design";
import { COMMON, useName } from "../../onboarding/labels";
import { included, sourceKey } from "../../onboarding/PickItems";
import type { Progress, Update } from "../../onboarding/progress";
import type { LayoutConflict, SourceView } from "../../onboarding/types";
import { countsOf, type Found } from "./model";

const ASIDE: Record<NonNullable<Instance["aside"]>, string> = {
  backup: "名字像备份或副本，先没勾",
  dated: "名字带日期，像备份，先没勾",
  other_tool: "名字像别的工具的文件夹，先没勾",
  unclear: "看不出是不是在用，先没勾",
};
const useOf = (set: string | null | undefined) =>
  !set || set === COMMON ? "都用" : useName(set);
export const configName = (i: Instance) => i.native_profile ?? place(i.home);

/** 找到的配置，一行一份：收不收、平时用来做什么、里面有多少。 */
export function Configs({
  progress,
  update,
  found,
  fresh,
  conflicts,
  follow,
  onReload,
  busy,
  more,
}: {
  progress: Progress;
  update: Update;
  found?: Found;
  /** 这份回答就是现在勾的这几份的，不是上一次的。 */
  fresh: boolean;
  conflicts: LayoutConflict[];
  /** 和现在用的对不上时，照现在用的来。 */
  follow: (conflict: LayoutConflict) => void;
  onReload: () => void;
  busy: boolean;
  /** 以后再收一批：说清哪几份是新的，在用的不改。 */
  more?: boolean;
}) {
  const { instances, unseen, loading, scanError, reload } = useAgents();
  const ticked = included(instances, progress);
  const counts = countsOf(instances, found?.preview.items ?? []);
  const again = () => {
    reload();
    onReload();
  };
  if (scanError)
    return (
      <Reused>
        <ErrorNotice error={scanError} retry={again} />
      </Reused>
    );
  if (!instances.length)
    return loading ? (
      <Bones rows={7} cols label="正在找这台电脑上的 agent" />
    ) : (
      <>
        <p>
          没有能收进来的配置。装好 agent、打开过一次以后再找，或者先进去自己写。
        </p>
        <Unseen unseen={unseen} />
        <div className="line">
          <Button onClick={again}>再找一次</Button>
        </div>
      </>
    );
  return (
    <section className="block" aria-label="这台电脑上的配置">
      <Table
        className="scan"
        head={
          <>
            <span />
            <span>配置</span>
            <span>平时用来</span>
            <span className="r">提示词</span>
            <span className="r">技能</span>
            <span className="r">连接</span>
          </>
        }
      >
        {instances.map((instance) => {
          const key = sourceKey(instance);
          const on = ticked.includes(instance);
          const list = instance.aside ? "added" : "excluded";
          const view = found?.views.get(key);
          const refused = instance.refused ?? found?.refused.get(key);
          const count = on && view ? counts.get(key) : undefined;
          const conflict = view && conflicts.find((c) => about(c, view));
          const number = (n: number | undefined) =>
            on && view ? (n ?? 0) : "";
          const name = configName(instance);
          return (
            <div
              className={on ? "tr" : "tr off"}
              key={key}
              role="group"
              aria-label={`${agentName(instance.agent)} ${name}`}
            >
              <input
                type="checkbox"
                className="box"
                checked={on}
                disabled={!!instance.refused || busy}
                aria-label={`收进 ${agentName(instance.agent)} ${name}`}
                onChange={() =>
                  update({
                    [list]: progress[list].includes(key)
                      ? progress[list].filter((k) => k !== key)
                      : [...progress[list], key],
                  })
                }
              />
              <span className="config">
                <span className="line">
                  <AgentMark agent={instance.agent} />
                  <span className="firm">{agentName(instance.agent)}</span>
                  <span
                    className="sub mono small clip"
                    title={oneLine(instance.home)}
                  >
                    {place(instance.home)}
                    {instance.native_profile && ` · ${instance.native_profile}`}
                  </span>
                </span>
                <Notes
                  instance={instance}
                  view={view}
                  ticked={ticked}
                  refused={refused}
                  more={more}
                />
              </span>
              <span>
                {on && !refused && !instance.refused && (
                  <Uses
                    name={`${agentName(instance.agent)} ${name}`}
                    view={view}
                    waiting={!fresh || busy}
                    chosen={progress.personas[key]}
                    fixed={!!more && !!view?.bound}
                    onChange={(persona) =>
                      update((old) => ({
                        personas: { ...old.personas, [key]: persona },
                      }))
                    }
                  />
                )}
              </span>
              <span className="r num">{number(count?.note)}</span>
              <span className="r num">{number(count?.skill)}</span>
              <span className="r num">{number(count?.mcp)}</span>
              {conflict && (
                <p className="mark at-name" role="alert">
                  {conflict.kind === "shared_root"
                    ? `它的几份配置都会读这里，不能只在${useName(conflict.wanted ?? "")}用。`
                    : `现在用的那一套里，它是「${useOf(conflict.bound)}」，这次选的是「${useOf(conflict.wanted)}」。已经写好的不会被盖掉，先定下来用哪个。`}{" "}
                  <button
                    type="button"
                    className="link"
                    aria-label={`${name} ${conflict.kind === "shared_root" ? "改成都用" : "照现在的来"}`}
                    disabled={busy || !fresh}
                    onClick={() => follow(conflict)}
                  >
                    {conflict.kind === "shared_root"
                      ? "改成都用"
                      : "照现在的来"}
                  </button>
                </p>
              )}
            </div>
          );
        })}
      </Table>
      <Unseen unseen={unseen} />
      <div className="line">
        <Button kind="txt" disabled={loading || busy} onClick={again}>
          {loading ? "正在找…" : "再找一次"}
        </Button>
      </div>
    </section>
  );
}
export const about = (c: LayoutConflict, s: SourceView) =>
  s.agent === c.agent &&
  s.root === c.home &&
  s.native_profile === c.native_profile;

/** 名字下面的几句：为什么没勾、能不能写、和谁共用一个文件夹。 */
function Notes({
  instance,
  view,
  ticked,
  refused,
  more,
}: {
  instance: Instance;
  view?: SourceView;
  ticked: Instance[];
  refused?: { path: string; reason: string };
  more?: boolean;
}) {
  const { skills_with: shared, skills_home: home } = instance;
  const alone =
    !more &&
    home &&
    ticked.includes(instance) &&
    !ticked.some((i) => i.agent === instance.agent && i.home === home);
  const notes: ReactNode[] = [];
  if (more && view)
    notes.push(view.bound ? "已经在用" : <strong>新的，会接上</strong>);
  if (instance.aside) notes.push(ASIDE[instance.aside]);
  if (instance.asking) notes.push("正在问版本");
  else if (instance.read_only)
    notes.push(
      <span className="mark">
        {instance.version
          ? "这个版本只能收进来，不能写"
          : instance.no_answer
            ? "这次没有问到版本，再找一次就好"
            : "认不出版本，只能收进来，不能写"}
      </span>,
    );
  if (view?.shared) notes.push("它的几份配置都会读这里，只能放都用的");
  else if (view && !(more && view.bound)) {
    if (view.from === "layout") notes.push("平时用来：照现在用的那一套");
    if (view.from === "profile") notes.push("平时用来：按名字猜的，不对就改");
  }
  if (refused)
    notes.push(
      <>
        <span className="mark">这份收不了，其他的照常。</span>{" "}
        <PathText path={refused.path} />：{oneLine(refused.reason)}
      </>,
    );
  else if (shared?.length)
    notes.push(
      <>
        和{" "}
        {shared.map((path, at) => (
          <Fragment key={path}>
            {at > 0 && "、"}
            <PathText path={path} />
          </Fragment>
        ))}{" "}
        共用技能文件夹：给其中一份的技能，另一份也会读到。
        {alone && (
          <span className="mark">
            只勾这一份时先不写进 agent，要把那一份也勾上。
          </span>
        )}
      </>,
    );
  if (!notes.length) return null;
  return (
    <span className="notes sub small wrap">
      {notes.map((note, at) => (
        <span key={at}>{note}</span>
      ))}
    </span>
  );
}

function Uses({
  name,
  view,
  chosen,
  waiting,
  fixed,
  onChange,
}: {
  name: string;
  view?: SourceView;
  chosen?: string;
  waiting: boolean;
  fixed: boolean;
  onChange: (persona: string) => void;
}) {
  if (!view && !chosen) return null;
  const set = (waiting && chosen) || view?.persona || COMMON;
  if (view?.shared || fixed) return <span className="sub">{useOf(set)}</span>;
  return (
    <select
      className="pick"
      value={set}
      title={useOf(set)}
      aria-label={`${name} 平时用来`}
      onChange={(event) => onChange(event.target.value)}
    >
      {[...new Set([COMMON, "work", "personal", set])].map((id) => (
        <option key={id} value={id}>
          {useOf(id)}
        </option>
      ))}
    </select>
  );
}

function Unseen({
  unseen,
}: {
  unseen: ReturnType<typeof useAgents>["unseen"];
}) {
  if (!unseen.length) return null;
  return (
    <div className="tight" role="status">
      <p className="mark">这些位置这次没能看，别的照常列出：</p>
      <ul className="tight dots">
        {unseen.map(({ agent, path, reason }) => (
          <li key={`${agent}${path}`}>
            {agent && `${agentName(agent)} `}
            <PathText path={path} /> {oneLine(reason)}。
          </li>
        ))}
      </ul>
      <p className="sub">处理好以后，点「再找一次」。</p>
    </div>
  );
}
