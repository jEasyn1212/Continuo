/** 放在 agent 文件夹之外、用链接接进来的技能：点了「读来源」才去读那个文件夹。 */
import type { Item, VendorGrant } from "./types";

/** A skill that lies outside its agent's folder; what is there is not read yet. */
export const isExternal = (item: Item) =>
  item.column.column === "local" && !!item.external;
/** 同一家的几份配置常常链到同一个文件夹，只报一次。 */
export const once = (places: VendorGrant["sources"]) => [
  ...new Map(places.map((p) => [`${p.agent} ${p.path}`, p])).values(),
];
export const vendorsPlaces = (links: Item[]) =>
  once(
    links.flatMap((item) =>
      item.sources.map(({ agent }) => ({ agent, path: item.external!.path })),
    ),
  );
export function outsideOf(items: Item[]) {
  const found = new Map<string, Item[]>();
  for (const item of items.filter(isExternal))
    found.set(item.id, [...(found.get(item.id) ?? []), item]);
  return found;
}
/** 第一次读：就读链接指到的地方，清单用找到的那一份。 */
export const firstGrant = (links: Item[]): VendorGrant => ({
  sources: vendorsPlaces(links),
  manifest:
    links.find((l) => l.external?.manifest)?.external?.manifest ?? undefined,
});
