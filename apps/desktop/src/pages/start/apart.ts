/** 几份同名、内容不一样的：怎么算一组，分开收时各叫什么、给谁用。 */
import type { Instance } from "../../common";
import { COMMON } from "../../onboarding/labels";
import { pickOf, sourceKey } from "../../onboarding/PickItems";
import type { Pick, Progress } from "../../onboarding/progress";
import type { Item } from "../../onboarding/types";
import { isId } from "../../onboarding/validate";
import { type Found, homeOf, type Picks } from "./model";

export interface Group {
  key: string;
  name: string;
  items: Item[];
}
/** 配置定了用途以后，核心会给开场的提示词补上用途当名字；去掉它才看得出原来是同一个名字。 */
function baseOf(item: Item) {
  const end = item.sources
    .map(({ persona }) => persona && `-${persona}`)
    .find((end) => end && item.id.endsWith(end));
  return item.kind === "note" && end ? item.id.slice(0, -end.length) : item.id;
}
export function groupsOf(items: Item[]): Group[] {
  const groups = new Map<string, Group>();
  for (const item of items) {
    const name = baseOf(item);
    const key = `${item.kind}/${name}`;
    const group = groups.get(key) ?? { key, name, items: [] };
    group.items.push(item);
    groups.set(key, group);
  }
  return [...groups.values()].filter((g) => g.items.length > 1);
}
/** 能跟着「都收」一起勾上的。要单独看过、单独点头的，还是一份一份来。 */
export const joins = (item: Item) =>
  item.selectable && !item.quote && !item.grant_warning;
const fromOthers = (item: Item) =>
  item.sources.some((s) => s.origin === "vendor");

const homesOf = (instances: Instance[], item: Item) => [
  ...new Set(item.sources.flatMap((s) => homeOf(instances, s) ?? [])),
];
/** 这一条除了原来那份配置，还会给哪几份读到：用途一样的几份分不开。 */
export function alsoOf(
  instances: Instance[],
  found: Found,
  item: Item,
  { set, only }: Pick,
): Instance[] {
  const homes = homesOf(instances, item);
  return instances.filter((i) => {
    const view = found.views.get(sourceKey(i));
    return (
      view &&
      !homes.includes(sourceKey(i)) &&
      (set === COMMON || set === view.persona) &&
      (!only?.length || only.includes(i.agent))
    );
  });
}

/** 分开收的时候顺带定了用途的那几份配置，和各自定成了什么。 */
export const setUp = (
  instances: Instance[],
  { items }: Group,
  personas: Progress["personas"],
): [Instance, string][] =>
  [...new Set(items.flatMap((i) => homesOf(instances, i)))].flatMap(
    (key): [Instance, string][] => {
      const instance = instances.find((i) => sourceKey(i) === key);
      const use = personas[key];
      return instance && use && use !== COMMON ? [[instance, use]] : [];
    },
  );

/** `~/.claude-personal` → personal；就叫 `~/.claude` 的没有可用的字。 */
function folderOf({ agent, home, native_profile }: Instance): string {
  const slug = (text: string) =>
    text
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "")
      .slice(0, 40)
      .replace(/-$/, "");
  if (native_profile) return slug(native_profile);
  const name = slug(home.split("/").filter(Boolean).at(-1) ?? "");
  const own = [agent, agent.split("-")[0]].find(
    (word) => name === word || name.startsWith(`${word}-`),
  );
  return own ? name.slice(own.length + 1) : name;
}
/** 猜一份配置平时用来做什么。猜的都写在「平时用来」里，人能改。 */
function useFor(instance: Instance, taken: Set<string>): string {
  const folder = folderOf(instance);
  if (folder)
    return isId(folder) && folder !== COMMON ? folder : `at-${folder}`;
  if (taken.has("personal") && !taken.has("work")) return "work";
  if (taken.has("work") && !taken.has("personal")) return "personal";
  return "main";
}

/**
 * 把一组里的几份都收下：名字按用途或文件夹补后缀，只给原来那份配置。一家有好几份配置、又都写着
 * 「都用」时，光改名字两份会一起装到两边，所以没定用途的顺带定下来；已经在用的那几份不改。
 */
export function apart({
  instances,
  found,
  group,
  items,
  picks,
  used,
}: {
  instances: Instance[];
  found: Found;
  group: Group;
  /** 这一次要收的几份。 */
  items: Item[];
  picks: Picks;
  /** 已经有人用的名字，`note/rules` 这样写。 */
  used: Set<string>;
}): { picks: Picks; personas: Progress["personas"] } {
  const uses = new Map<string, string>();
  for (const [key, { persona }] of found.views)
    if (persona && persona !== COMMON) uses.set(key, persona);
  const at = (key: string) => instances.find((i) => sourceKey(i) === key)!;
  const personas: Progress["personas"] = {};
  const unset = [...new Set(items.flatMap((i) => homesOf(instances, i)))]
    .filter((key) => {
      const view = found.views.get(key);
      const own = [...found.views].filter(([k]) => at(k).agent === view?.agent);
      return (
        view && !view.shared && !view.bound && !uses.has(key) && own.length > 1
      );
    })
    // 文件夹名里有字的先定，剩下的才知道该叫什么。
    .sort((a, b) => Number(!folderOf(at(a))) - Number(!folderOf(at(b))));
  for (const key of unset) {
    const { agent } = at(key);
    const taken = new Set(
      [...uses].flatMap(([k, use]) => (at(k).agent === agent ? [use] : [])),
    );
    uses.set(key, (personas[key] = useFor(at(key), taken)));
  }

  const names = new Set(used);
  const next: Picks = {};
  const ordered = [...items].sort(
    (a, b) => Number(fromOthers(b)) - Number(fromOthers(a)),
  );
  for (const item of ordered) {
    const homes = homesOf(instances, item);
    const mine = [...new Set(homes.map((key) => uses.get(key)))];
    const use = (mine.length === 1 && mine[0]) || "";
    const agent = item.sources[0].agent;
    const folder = homes[0] ? folderOf(at(homes[0])) : "";
    const called = (end: string) =>
      `${group.name.slice(0, 63 - end.length).replace(/-+$/, "")}-${end}`;
    const free = (name: string) =>
      isId(name) && !names.has(`${item.kind}/${name}`);
    const saved = pickOf(item, picks[item.key]);
    const ends = [use, folder, use && `${use}-${agent}`, agent].filter(Boolean);
    for (let n = 2; n < 100; n++) ends.push(`${ends[0]}-${n}`);
    // 人起过名字的留着；别人写的技能不能改名。
    const name = fromOthers(item)
      ? item.id
      : saved.on && ![item.id, group.name].includes(saved.id) && free(saved.id)
        ? saved.id
        : (ends.map(called).find(free) ?? item.id);
    if (fromOthers(item) && !free(name)) continue;
    names.add(`${item.kind}/${name}`);
    // 给哪种配置用不另外写死，跟着它自己那份配置的用途走。
    const { set: _, ...rest } = picks[item.key] ?? {};
    next[item.key] = {
      ...rest,
      on: true,
      id: name,
      only: [...new Set(item.sources.map((s) => s.agent))],
    };
  }
  return { picks: next, personas };
}
