import { useState, type ReactNode } from "react";
import { Button } from "../../design";
import { pickOf } from "../../onboarding/PickItems";
import type { Item } from "../../onboarding/types";
import type { Picks } from "./model";
import { type Group, joins } from "./apart";

const MANY = 3;
/** 收哪几份说定了没有：收了一份以上，或者每一份都说了不收。 */
export const decided = ({ items }: Group, picks: Picks) =>
  items.some((i) => pickOf(i, picks[i.key]).on) ||
  items.every((i) => !joins(i) || picks[i.key]?.on === false);

/** 几份同名、内容不一样的，一起定：都收（分开起名），或者只收一份。 */
export function Same({
  group,
  picks,
  problems,
  busy,
  uses,
  split,
  just,
  drop,
  row,
}: {
  group: Group;
  picks: Picks;
  problems: Record<string, string>;
  busy: boolean;
  /** 这几份配置现在定的用途。 */
  uses: string[];
  split: (items: Item[]) => void;
  just: (item: Item) => void;
  drop: (item: Item) => void;
  row: (item: Item, actions: ReactNode) => ReactNode;
}) {
  const { name, items } = group;
  const [look, setLook] = useState(items.length <= MANY);
  const on = items.filter((i) => pickOf(i, picks[i.key]).on);
  const able = items.filter((i) => joins(i) || on.includes(i));
  const wrong = items.some((i) => problems[i.key]);
  const open = look || wrong;
  const left = items.length - on.length;
  return (
    <li className="same tight" aria-label={`${name} 有 ${items.length} 份`}>
      <div className="line apart">
        <span className="grow">
          <span className="wrap">
            <span className="firm">{name}</span> 有 {items.length}{" "}
            份，内容不一样
          </span>
          <br />
          <span className="sub small">
            {on.length > 1
              ? `收 ${on.length} 份，各叫各的名字${left ? `，另外 ${left} 份不收` : ""}`
              : on.length
                ? `只收一份，另外 ${left} 份不收`
                : decided(group, picks)
                  ? "都不收"
                  : able.length > 1
                    ? "都收的话，每份另起名字，只给它原来那份配置用"
                    : "挑一份收，或者都不收"}
          </span>
        </span>
        {able.length > 1 && on.length < able.length && (
          <Button
            disabled={busy}
            aria-label={`${name} 都收，分开起名`}
            onClick={() => {
              setLook(true);
              split(able);
            }}
          >
            都收，分开起名
          </Button>
        )}
        {items.length > MANY && (
          <Button
            kind="txt"
            disabled={wrong}
            aria-expanded={open}
            aria-label={`${name} ${open ? "收起" : "一份一份看"}`}
            onClick={() => setLook(!open)}
          >
            {open ? "收起" : "一份一份看"}
          </Button>
        )}
      </div>
      {uses.length > 0 && (
        <p className="mid small">
          上面的「平时用来」也跟着定了
          {uses.length <= MANY && `：${uses.join("，")}`}
          。这几份配置里别的内容也只给它自己用，不对就在上面改。
        </p>
      )}
      {open && (
        <ul>
          {items.map((item) => {
            const mine = on.includes(item);
            return row(
              item,
              <>
                {joins(item) && !(mine && on.length === 1) && (
                  <Button kind="txt" disabled={busy} onClick={() => just(item)}>
                    只收这一份
                  </Button>
                )}
                {!mine && on.length > 0 && joins(item) && (
                  <Button
                    kind="txt"
                    disabled={busy}
                    onClick={() => split([...on, item])}
                  >
                    也收
                  </Button>
                )}
                {mine && (
                  <Button kind="txt" disabled={busy} onClick={() => drop(item)}>
                    不收
                  </Button>
                )}
              </>,
            );
          })}
        </ul>
      )}
    </li>
  );
}
