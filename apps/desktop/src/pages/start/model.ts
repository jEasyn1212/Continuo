/** 第 2 步里算东西的部分：在旧引导的 `PickItems` 之上，只加这一页要多知道的。 */
import {
  agentName,
  oneLine,
  place,
  plainText,
  type Instance,
} from "../../common";
import { COMMON, useName } from "../../onboarding/labels";
import {
  answered,
  included,
  pickOf,
  sourceKey,
} from "../../onboarding/PickItems";
import type { Pick, Progress } from "../../onboarding/progress";
import type {
  BatchPreview,
  Destination,
  Item,
  Kind,
  RefusedSource,
  SourceView,
} from "../../onboarding/types";

export type Picks = Progress["picks"];
export type Secret = Item["secrets"][number];

/** 找到的东西，连同每一份配置的回答。回答按问的顺序给，所以和问的那一份一起记下来。 */
export interface Found {
  preview: BatchPreview;
  views: Map<string, SourceView>;
  refused: Map<string, RefusedSource>;
}
export function foundOf(
  instances: Instance[],
  progress: Progress,
  preview: BatchPreview,
): Found {
  const asked = included(instances, progress);
  return {
    preview,
    views: new Map(
      answered(instances, progress, preview).flatMap((i, at) =>
        preview.sources[at] ? [[sourceKey(i), preview.sources[at]]] : [],
      ),
    ),
    refused: new Map(
      preview.refused?.map((r) => [sourceKey(asked[r.source]), r]),
    ),
  };
}

const sameName = (items: Item[], item: Item) =>
  items.some((i) => i !== item && i.kind === item.kind && i.id === item.id);
/**
 * 只差密钥没定的连接，这一页会当面问（默认加密后同步，认不出的先回答），所以先勾上；别的要人看过
 * 原因的，照旧不勾。人自己勾过、去掉过的不动。
 */
export function startPicks(
  items: Item[],
  picks: Picks,
  taken: Record<string, unknown>,
): Picks {
  const all = { ...picks };
  for (const item of items)
    if (
      item.kind === "mcp" &&
      item.column.column === "attention" &&
      item.selectable &&
      item.secrets.length > 0 &&
      !item.grant_warning &&
      !item.unreadable &&
      !(item.key in taken) &&
      !sameName(items, item)
    )
      all[item.key] = { on: true, ...all[item.key] };
  return all;
}
/** 要人看过原因再决定收不收。只差密钥的连接不算，那是下面两块的事。 */
export const asksFirst = (
  items: Item[],
  item: Item,
  taken: Record<string, unknown>,
) =>
  !!item.unreadable ||
  !!item.grant_warning ||
  item.key in taken ||
  (item.column.column === "attention" &&
    !(item.selectable && item.secrets.length > 0 && !sameName(items, item)));

/** 一条东西是在哪一份配置里找到的。认不准时算在这一家的第一份上。 */
export function homeOf(
  instances: Instance[],
  { agent, profile, source: { path } }: Item["sources"][number],
): string | null {
  const own = instances.filter((i) => i.agent === agent);
  const same = own.filter((i) => (i.native_profile ?? null) === profile);
  const inside = same
    .filter((i) => place(path).startsWith(place(i.home)))
    .sort((a, b) => b.home.length - a.home.length)[0];
  const found = inside ?? same[0] ?? own[0];
  return found ? sourceKey(found) : null;
}
/** 每份配置里有几条提示词、几个技能、几条连接。 */
export function countsOf(instances: Instance[], items: Item[]) {
  const counts = new Map<string, Record<Kind, number>>();
  for (const item of items) {
    const homes = new Set(item.sources.map((s) => homeOf(instances, s)));
    for (const home of homes) {
      if (!home) continue;
      const count = counts.get(home) ?? { note: 0, skill: 0, mcp: 0 };
      count[item.kind]++;
      counts.set(home, count);
    }
  }
  return counts;
}

/** 认不出的字段要问的一处：能加密的一个一个问；启动命令里的字没法加密，一条连接合起来问一次。 */
export interface Doubt {
  key: string;
  item: Item;
  fields: Secret[];
  /** 都答了才有：是密钥，还是不是。 */
  answer: "yes" | "no" | null;
  /** 说成密钥也没有地方放，只能这条不收。 */
  plainOnly: boolean;
}
export function doubtsOf(items: Item[], picks: Picks): Doubt[] {
  return items.flatMap((item) => {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) return [];
    const doubts = item.secrets.filter((s) => s.uncertain);
    const doubt = (fields: Secret[], plainOnly: boolean): Doubt => {
      const chosen = fields.map((s) => pick.secrets?.[s.key]);
      return {
        key: `${item.key}/${fields[0].key}`,
        item,
        fields,
        plainOnly,
        answer: chosen.some((c) => !c)
          ? null
          : chosen.every((c) => c === "plain")
            ? "no"
            : "yes",
      };
    };
    const fixed = doubts.filter((s) => !s.options.includes("encrypted"));
    return [
      ...doubts
        .filter((s) => s.options.includes("encrypted"))
        .map((s) => doubt([s], false)),
      ...(fixed.length ? [doubt(fixed, true)] : []),
    ];
  });
}

/** 勾上的连接里要定去向的密钥。认不出、又说了不是密钥的不算。 */
export interface Kept {
  item: Item;
  secret: Secret;
  to: Destination;
}
export const keptOf = (items: Item[], picks: Picks): Kept[] =>
  items.flatMap((item) => {
    const pick = pickOf(item, picks[item.key]);
    return pick.on
      ? item.secrets.flatMap((secret) => {
          const to = pick.secrets?.[secret.key];
          return to && to !== "plain" ? [{ item, secret, to }] : [];
        })
      : [];
  });
/** 会原样写进仓库的字段。 */
export const plainOf = (items: Item[], picks: Picks) =>
  items.flatMap((item) => {
    const pick = pickOf(item, picks[item.key]);
    const fields = item.secrets.filter(
      (s) => pick.secrets?.[s.key] === "plain",
    );
    return pick.on && fields.length ? [{ item, fields }] : [];
  });
/** 把一批密钥改成同一个去处；这一条不让这样放的，保持原样。 */
export function sendAll(picks: Picks, kept: Kept[], to: Destination): Picks {
  const next = { ...picks };
  for (const { item, secret } of kept) {
    if (!secret.options.includes(to)) continue;
    const pick = pickOf(item, next[item.key]);
    next[item.key] = {
      ...next[item.key],
      secrets: { ...pick.secrets, [secret.key]: to },
    };
  }
  return next;
}

/** 一条连接里认不出的几处，放在一起问。 */
export function byItem(doubts: Doubt[]): { item: Item; doubts: Doubt[] }[] {
  return [...new Set(doubts.map((d) => d.item))].map((item) => ({
    item,
    doubts: doubts.filter((d) => d.item === item),
  }));
}
/** 设置文件里往下找到这一条的几层，最后一层是它自己的名字。 */
export const insideOf = (locator: string | null | undefined): string =>
  (locator ?? "")
    .split("/")
    .slice(1, -1)
    .map((part) => place(part.replaceAll("~1", "/").replaceAll("~0", "~")))
    .join(" → ");
/** 几处一起说。核心不给参数的原文和程序名，只说是第几个，所以写成在文件里找得到的样子。 */
export function fieldsText(fields: Secret[]): string {
  const args: string[] = [];
  const others: string[] = [];
  for (const { field } of fields) {
    const [, n] = /^第 (\d+) 个参数$/.exec(field) ?? [];
    if (n) args.push(n);
    else others.push(fieldText(field));
  }
  return [args.length && `args 里第 ${args.join("、")} 个参数`, ...others]
    .filter(Boolean)
    .join("、");
}

/** `/headers/Authorization` → 请求头 Authorization；认不出的写法原样。 */
export function fieldText(field: string): string {
  const [, group, name] =
    /^\/(headers|http_headers|env)\/(.+)$/.exec(field) ?? [];
  if (!group) return oneLine(field);
  return `${group === "env" ? "环境变量" : "请求头"} ${oneLine(name)}`;
}
export const useText = (set: string) =>
  set === COMMON
    ? "都用"
    : /[a-z]/i.test(useName(set))
      ? `只在 ${useName(set)} 用`
      : `只在${useName(set)}用`;
/** 收进来以后给谁。 */
export const whoText = ({ set, only }: Pick) =>
  [
    only?.length ? `给 ${only.map(agentName).join("、")}` : "给所有 agent",
    set !== COMMON && useText(set),
  ]
    .filter(Boolean)
    .join("，");

/** 核心对几份同名、内容不一样的说法；这一页把它们并成一组来说。 */
export const SAME_NAME = "同名但内容不同，请分别选择 ID";
const WHY: Record<string, string> = {
  "目标已存在，请选择其他 ID，原有内容不会被覆盖":
    "库里已经有这个名字，内容不一样。换个名字，两份就都留着；库里那份不动",
  "库里已经有这个技能的另一个版本，请在知识库里更新它":
    "库里已经有它的另一个版本，要换版本到「技能」里更新",
  需提供来源锁: "是别人写的，还认不出从哪来，先补上来源",
  第三方来源锁和快照需确认: "是别人写的，看过来源再收",
};
export const whyText = (reason: string) => WHY[reason] ?? plainText(reason);
