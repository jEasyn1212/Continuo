import { useState, type ReactNode } from "react";
import {
  agentName,
  oneLine,
  PathText,
  place,
  type Instance,
} from "../../common";
import { Button, Check, Field, More } from "../../design";
import {
  COMMON,
  effectNames,
  encryptable,
  suggestionText,
  useName,
} from "../../onboarding/labels";
import { pickOf } from "../../onboarding/PickItems";
import type { Pick, Progress, Update } from "../../onboarding/progress";
import { isExternal } from "../../onboarding/Vendors";
import type { Item, Kind, VendorGrant } from "../../onboarding/types";
import { Both, Quoted } from "./Compare";
import {
  asksFirst,
  type Found,
  type Picks,
  SAME_NAME,
  useText,
  whoText,
  whyText,
} from "./model";
import { configName } from "./Configs";
import { Origin, Outside } from "./Outside";
import { Told } from "./parts";
import { alsoOf, type Group, groupsOf, setUp } from "./apart";
import { decided, Same } from "./Same";

const KINDS: [Kind, string][] = [
  ["note", "提示词"],
  ["skill", "技能"],
  ["mcp", "MCP 连接"],
];
interface Shared {
  found: Found;
  picks: Picks;
  /** 每一条的名字有什么不对。 */
  problems: Record<string, string>;
  /** 收进来以后装到哪几份；还没算出来就没有。 */
  reach?: Map<string, string[]>;
  landing: (target: string) => string;
  agents: string[];
  busy: boolean;
  set: (item: Item, patch: Partial<Pick>) => void;
  update: Update;
  instances: Instance[];
  /** 清单是照现在选的读的，不是上一次的。 */
  fresh: boolean;
}

/** 收进来的内容：三类各一行，写着几条；展开以后一条一条挑，要人看过原因的排在最上面。 */
export function Items({
  grants,
  reload,
  split,
  just,
  personas,
  ...shared
}: Shared & {
  personas: Progress["personas"];
  /** 这几份都收，分开起名。 */
  split: (group: Group, items: Item[]) => void;
  /** 一组里只收这一份。 */
  just: (group: Group, item: Item) => void;
  grants: Record<string, VendorGrant>;
  reload: () => void;
}) {
  const { found, picks, problems, set } = shared;
  const { items, differences = {}, vendors } = found.preview;
  const usesOf = (group: Group) =>
    group.items.filter((i) => pickOf(i, picks[i.key]).on).length > 1
      ? setUp(shared.instances, group, personas)
      : [];
  // 同几份配置的用途，只在第一组里说一次。
  const said = groupsOf(items.filter((i) => !isExternal(i))).filter(
    (group, at, all) =>
      usesOf(group).some(
        ([i]) =>
          !all.slice(0, at).some((g) => usesOf(g).some(([j]) => i === j)),
      ),
  );
  const [look, setLook] = useState<Partial<Record<Kind, boolean>>>({});
  return (
    <section className="block" aria-label="收进来的内容">
      <h2>收进来的内容</h2>
      <ul className="rows kinds">
        {KINDS.map(([kind, title]) => {
          const all = items.filter((i) => i.kind === kind && !isExternal(i));
          const outside = items.filter((i) => i.kind === kind && isExternal(i));
          // 同名的并成一组，一起定。
          const groups = groupsOf(all);
          const single = all.filter(
            (i) => !groups.some((g) => g.items.includes(i)),
          );
          const first = single.filter((i) => asksFirst(items, i, differences));
          const rest = single.filter((i) => !first.includes(i));
          const on = all.filter((i) => pickOf(i, picks[i.key]).on);
          const waiting = first.filter((i) => !on.includes(i)).length;
          const undecided = groups.filter((g) => !decided(g, picks)).length;
          const wrong = all.some((i) => problems[i.key]);
          // 等人看过原因的不藏起来。
          const open = wrong || (look[kind] ?? waiting + undecided > 0);
          const vendor = all.filter((i) => i.pins?.length && i.selectable);
          const left = vendor.filter((i) => !on.includes(i));
          return (
            <li key={kind}>
              <div className="line">
                <span className="kind">{title}</span>
                <span className="num strong count">{on.length}</span>
                <span className="sub grow">
                  {all.length + outside.length === 0
                    ? "没有新的"
                    : summary(kind, all, on, outside.length)}
                  {undecided > 0 && (
                    <span className="mark">，{undecided} 组同名的还没定</span>
                  )}
                  {waiting > 0 && (
                    <span className="mark">，{waiting} 条没勾，先看原因</span>
                  )}
                </span>
                {all.length + outside.length > 0 && (
                  <Button
                    kind="txt"
                    aria-expanded={open}
                    aria-label={`${title}${open ? "收起" : "挑一挑"}`}
                    disabled={wrong}
                    onClick={() => setLook({ ...look, [kind]: !open })}
                  >
                    {open ? "收起" : "挑一挑"}
                  </Button>
                )}
              </div>
              {open && (
                <div className="picks scroll" tabIndex={-1}>
                  {left.length > 1 && (
                    <div className="line">
                      <Button
                        disabled={shared.busy}
                        onClick={() =>
                          left.forEach((i) => set(i, { on: true }))
                        }
                      >
                        认出来源的 {left.length} 个都勾上
                      </Button>
                    </div>
                  )}
                  <ul>
                    {groups.map((group) => (
                      <Same
                        key={group.key}
                        group={group}
                        picks={picks}
                        problems={problems}
                        busy={shared.busy}
                        uses={
                          said.some((g) => g.key === group.key)
                            ? usesOf(group).map(
                                ([i, use]) =>
                                  `${configName(i)} 是${useName(use)}`,
                              )
                            : []
                        }
                        split={(some) => {
                          // 定完了也留着，看得到新名字。
                          setLook({ ...look, [kind]: true });
                          split(group, some);
                        }}
                        just={(item) => {
                          setLook({ ...look, [kind]: true });
                          just(group, item);
                        }}
                        drop={(item) => {
                          setLook({ ...look, [kind]: true });
                          set(item, { on: false });
                        }}
                        row={(item, actions) => (
                          <Row
                            key={item.key}
                            item={item}
                            first={false}
                            actions={actions}
                            {...shared}
                          />
                        )}
                      />
                    ))}
                    {[...first, ...rest].map((item) => (
                      <Row
                        key={item.key}
                        item={item}
                        first={first.includes(item)}
                        {...shared}
                      />
                    ))}
                  </ul>
                  {kind === "skill" && (
                    <Outside
                      items={outside}
                      views={vendors}
                      grants={grants}
                      busy={shared.busy}
                      update={shared.update}
                      reload={reload}
                    />
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function summary(kind: Kind, all: Item[], on: Item[], outside: number): string {
  const merged = all.filter((i) => placesOf(i).length > 1 && !i.pins?.length);
  const secrets = on.filter((i) => i.secrets.some((s) => !s.uncertain));
  const vendor = all.filter((i) => i.pins?.length);
  return (
    [
      merged.length > 0 && `${merged.length} 条在几份里一样，合成了一份`,
      vendor.length > 0 && `${vendor.length} 个是别人写的，来源认出来了`,
      outside > 0 && `${outside} 个从别处链接来，还没读`,
      kind === "mcp" && secrets.length > 0 && `${secrets.length} 条带着密钥`,
    ]
      .filter(Boolean)
      .join("，") || `一共 ${all.length}`
  );
}
/** 一家的几个 profile 常常读同一个文件，那是一处。 */
const placesOf = (item: Item) =>
  item.sources.filter(
    ({ source: { path, locator } }, index, all) =>
      all.findIndex(
        ({ source }) =>
          source.path === path &&
          (source.locator ?? null) === (locator ?? null),
      ) === index,
  );

function Row({
  item,
  first,
  actions,
  found,
  picks,
  problems,
  reach,
  landing,
  agents,
  busy,
  set,
  update,
  instances,
  fresh,
}: Shared & {
  item: Item;
  first: boolean;
  /** 同名的一组里的一份：用位置认它，收不收用这几个按钮。 */
  actions?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const pick = pickOf(item, picks[item.key]);
  const problem = problems[item.key];
  const both = found.preview.differences?.[item.key];
  const places = placesOf(item);
  const vendor = item.sources.some((s) => s.origin === "vendor");
  const effects = effectNames(item.effects);
  const targets = reach?.get(item.key);
  const label = actions
    ? places.map((s) => place(s.source.path)).join("、")
    : item.id;
  const also =
    actions && fresh && pick.on ? alsoOf(instances, found, item, pick) : [];
  const toggle = () =>
    set(item, {
      on: !pick.on,
      ...(item.quote && { quote_description: !pick.on }),
    });
  const notes = [
    (actions ? pick.on : pick.id !== item.id) && `存成 ${oneLine(pick.id)}`,
    item.column.column === "local"
      ? "只留在这台电脑，不进库"
      : pick.on && whoText(pick),
    pick.encrypt && "整份加密",
    places.length > 1 &&
      (item.pins?.length ?? 0) < 2 &&
      `${places.length} 处一样，合成一份`,
    first && !item.pins?.length && place(places[0].source.path),
  ].filter(Boolean);
  const say = [
    item.unreadable &&
      `${item.unreadable}。${pick.on ? "" : "只有它先不收，不影响其他的。"}`,
    item.column.reason &&
      (first || actions) &&
      // 一组里已经说过的，密钥另外有地方问的，改了名字就没事的，不再说。
      !(
        actions &&
        (item.column.reason === SAME_NAME ||
          (item.selectable && item.secrets.length > 0) ||
          pick.id !== item.id)
      ) &&
      (!item.unreadable || item.quote) &&
      whyText(item.column.reason),
    item.grant_warning && `换过去以后会用不了：${item.grant_warning}`,
    ...item.warnings.filter((w) => w !== item.grant_warning),
  ].filter((text) => !!text) as string[];
  const tags = (
    <>
      {effects.map((name) => (
        <span key={name} className="mark small">
          {name}
        </span>
      ))}
      <span className="sub small clip">{notes.join(" · ")}</span>
    </>
  );
  return (
    <li className="pick-row" aria-label={label}>
      <div className="line">
        {actions ? (
          <span className="grow">
            <span className="wrap mono small">{label}</span>
            <span className="line">{tags}</span>
          </span>
        ) : (
          <label className="line grow">
            <input
              type="checkbox"
              className="box"
              checked={pick.on}
              disabled={busy || !item.selectable || (!!item.quote && !pick.on)}
              onChange={toggle}
            />
            <span className="clip title" title={item.id}>
              {item.id}
            </span>
            {tags}
          </label>
        )}
        {actions}
        {item.selectable && (pick.on || !actions) && (
          <More
            label={`${label} 更多`}
            items={[
              pick.on && {
                text: open ? "收起" : "改名字、给谁用",
                onSelect: () => setOpen(!open),
              },
              pick.on &&
                encryptable(item) && {
                  text: pick.encrypt ? "不整份加密" : "整份加密",
                  onSelect: () => set(item, { encrypt: !pick.encrypt }),
                },
              !pick.on && {
                text: open ? "收起" : "看来自哪里",
                onSelect: () => setOpen(!open),
              },
            ]}
          />
        )}
      </div>
      <div className="about small">
        {say.map((text) => (
          <p key={text} className={first ? "mark wrap" : "mid wrap"}>
            <Told text={text} />
          </p>
        ))}
        {pick.on && targets && !targets.length && (
          <p className="mark">这台电脑上哪儿都装不到，只会存进库里。</p>
        )}
        {also.length > 0 && (
          <p className="mid">
            也会装到 {also.map(configName).join("、")}
            。想各用各的，在上面把它们的「平时用来」改成不一样的。
          </p>
        )}
        {pick.encrypt && item.encryption_prompt && (
          <p className="sub">{item.encryption_prompt}</p>
        )}
        {item.quote && (
          <>
            <Check checked={pick.on} disabled={busy} onChange={toggle}>
              给 {item.id} 的说明加上引号再收
              <span className="sub">
                {" "}
                只改存进库里的那份，agent 里的原文件不动。改的是第{" "}
                {item.quote.line} 行
              </span>
            </Check>
            <Quoted item={item} />
          </>
        )}
        {both && <Both id={item.id} items={both} />}
        <Origin
          item={item}
          view={found.preview.vendors.find((v) => v.id === item.id)}
          update={update}
        />
        {(open || problem) && (
          <div className="form more">
            {pick.on && (
              <>
                <Field
                  label="名字"
                  wrong={problem}
                  note={vendor && "别人写的技能不能改名"}
                >
                  <input
                    className="in mono"
                    value={pick.id}
                    disabled={vendor || busy}
                    spellCheck={false}
                    autoCapitalize="off"
                    aria-label={`${label} 的名字`}
                    aria-invalid={!!problem}
                    onChange={(event) => set(item, { id: event.target.value })}
                  />
                </Field>
                <Field label="哪种配置用" note={suggestionText(item)}>
                  <select
                    className="pick auto"
                    value={pick.set}
                    disabled={busy}
                    aria-label={`${label} 哪种配置用`}
                    onChange={(event) => set(item, { set: event.target.value })}
                  >
                    {[
                      ...new Set([
                        COMMON,
                        "work",
                        "personal",
                        item.suggestion?.set ?? COMMON,
                        pick.set,
                      ]),
                    ].map((id) => (
                      <option key={id} value={id}>
                        {useText(id)}
                      </option>
                    ))}
                  </select>
                </Field>
                <Field label="给哪些 agent">
                  <Only
                    item={item}
                    only={pick.only ?? []}
                    agents={agents}
                    disabled={busy}
                    onChange={(only) => set(item, { only })}
                  />
                </Field>
                {targets && targets.length > 0 && (
                  <Field label="会装到">
                    <p>{targets.map(landing).join("、")}</p>
                  </Field>
                )}
              </>
            )}
            <Field label="来自">
              <ul aria-label={`${label} 的来源`}>
                {places.map((s, index) => (
                  <li key={index}>
                    {agentName(s.agent)}
                    {s.profile && ` · ${s.profile}`}{" "}
                    <PathText path={s.source.path} />
                  </li>
                ))}
              </ul>
            </Field>
          </div>
        )}
      </div>
    </li>
  );
}

/** 给哪几家。点了名，以后新接上的就不算在里面。 */
function Only({
  item,
  only,
  agents,
  disabled,
  onChange,
}: {
  item: Item;
  only: string[];
  agents: string[];
  disabled: boolean;
  onChange: (only: string[]) => void;
}) {
  const own = [...new Set(item.sources.map((s) => s.agent))];
  return (
    <div role="group" aria-label={`${item.id} 给哪些 agent`}>
      <Check
        checked={!only.length}
        disabled={disabled}
        onChange={() => onChange(only.length ? [] : own)}
      >
        所有 agent，以后新接上的也算
      </Check>
      {only.length > 0 &&
        [...new Set([...agents, ...only])].map((agent) => {
          const on = only.includes(agent);
          return (
            <Check
              key={agent}
              checked={on}
              // 最后一家去不掉：一家都不写就等于所有。
              disabled={disabled || (on && only.length === 1)}
              onChange={() =>
                onChange(
                  on ? only.filter((a) => a !== agent) : [...only, agent],
                )
              }
            >
              {agentName(agent)}
            </Check>
          );
        })}
    </div>
  );
}
