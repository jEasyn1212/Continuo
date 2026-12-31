import { agentName, place, type Instance } from "../../common";
import { COMMON, encryptable } from "./labels";
import type { Pick, Progress } from "./progress";
import type { BatchPreview, Item, SourceView } from "./types";
import { isId } from "./validate";

export const sourceKey = (i: Instance) =>
  `${i.agent}#${i.home}#${i.native_profile ?? ""}`;
/** What may not be in use is only read when the person says so, the rest unless they say no. */
export const reads = (i: Instance, { excluded, added }: Progress) =>
  !i.refused &&
  (i.aside ? added.includes(sourceKey(i)) : !excluded.includes(sourceKey(i)));
/** The configurations to read, in the order the service answers about them. */
export const included = (instances: Instance[], progress: Progress) =>
  instances.filter((i) => reads(i, progress));
/** Those of them the service answers about in `sources`: without what it refused. */
export const answered = (
  instances: Instance[],
  progress: Progress,
  found: BatchPreview,
) =>
  included(instances, progress).filter(
    (_, at) => !found.refused?.some((r) => r.source === at),
  );
export const sourcesOf = (instances: Instance[], progress: Progress) =>
  included(instances, progress).map((i) => ({
    agent: i.agent,
    root: i.home,
    ...(i.native_profile && { native_profile: i.native_profile }),
    ...(progress.personas[sourceKey(i)] && {
      persona: progress.personas[sourceKey(i)],
    }),
  }));

/** The folders of third-party skills the person opened, for the configurations still read. */
export function vendorsOf(instances: Instance[], progress: Progress) {
  const agents = new Set(included(instances, progress).map((i) => i.agent));
  return Object.entries(progress.vendors)
    .map(([id, grant]) => ({
      id,
      ...grant,
      sources: grant.sources.filter((s) => agents.has(s.agent)),
    }))
    .filter((grant) => grant.sources.length > 0);
}

/** The service's proposal; what it marks for attention waits for the person. */
export function pickOf(item: Item, saved: Partial<Pick> | undefined): Pick {
  const { column, set } = item.column;
  const defaults = Object.fromEntries(
    item.secrets
      .filter((s) => !s.uncertain)
      .map((s) => [s.key, "encrypted" as const]),
  );
  const pick = {
    // What would stop working is for the person to bring in.
    on: (column === "common" || column === "persona") && !item.grant_warning,
    id: item.id,
    set: item.suggestion?.set ?? set ?? COMMON,
    only: item.suggestion?.only ?? [],
    encrypt: false,
    ...saved,
    secrets: { ...defaults, ...saved?.secrets },
  };
  // Its text would change, so only the person's own tick for exactly that brings it in.
  const agreed = !item.quote || !!saved?.quote_description;
  return { ...pick, on: pick.on && item.selectable && agreed };
}

/** Uncertain fields on ticked connections that have no choice yet. */
export function undecidedSecrets(items: Item[], picks: Progress["picks"]) {
  const missing: Record<string, string[]> = {};
  for (const item of items) {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) continue;
    const fields = item.secrets
      .filter((s) => s.uncertain && !pick.secrets?.[s.key])
      .map((s) => s.field);
    if (fields.length > 0) missing[item.key] = fields;
  }
  return missing;
}

/** What `import.batch_preview` and `import.batch_commit` take, from the ticked items. */
export function choicesOf(items: Item[], picks: Progress["picks"]) {
  return Object.fromEntries(
    items
      .map((item) => [item, pickOf(item, picks[item.key])] as const)
      .filter(([, pick]) => pick.on)
      .map(([item, { id, set, only, encrypt, secrets }]) => {
        const chosen = Object.fromEntries(
          Object.entries(secrets ?? {}).filter(([, v]) => Boolean(v)),
        );
        return [
          item.key,
          {
            id,
            set,
            ...(only?.length && { only }),
            ...(encryptable(item) && encrypt && { encrypt }),
            ...(item.secrets.length > 0 && { secrets: chosen }),
            ...(item.quote && { quote_description: true }),
          },
        ];
      }),
  );
}

/** Why the ticked names cannot be used, by item. */
export function nameProblems(
  items: Item[],
  picks: Progress["picks"],
  /** Items whose found name means something else in the library. */
  taken: Record<string, unknown> = {},
) {
  const seen = new Map<string, string>();
  const problems: Record<string, string> = {};
  for (const item of items) {
    const pick = pickOf(item, picks[item.key]);
    if (!pick.on) continue;
    const name = `${item.kind}/${pick.id}`;
    if (!isId(pick.id))
      problems[item.key] =
        "只能用小写字母、数字和短横线，以字母开头，最多 64 个字。";
    else if (item.key in taken && pick.id === item.id)
      problems[item.key] =
        "库里已经有这个名字。换一个名字，两份就都留着；库里的那份不会被改。";
    else if (seen.has(name))
      problems[item.key] = problems[seen.get(name)!] = "和另一项重名了。";
    seen.set(name, item.key);
  }
  return problems;
}

/** Read, but not in the layout yet. */
export const unbound = (views: SourceView[]) =>
  views.filter((view) => view.bound === false);
export const viewName = ({ agent, native_profile, root }: SourceView) =>
  `${agentName(agent)}（${native_profile ?? place(root)}）`;
