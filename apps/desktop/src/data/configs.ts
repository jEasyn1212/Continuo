import type { Landing } from "../common/agents";
import type { Config } from "./who";

/** 布局里写的那几行（`library.read` 的 `fields.targets`），只取和组合有关的。 */
export interface Written {
  id: string;
  set?: string;
  native_profiles?: Record<string, string>;
}

/**
 * 一处落点就是一份配置。它读哪一份组合：本机服务算出来的最准（这台电脑可以另外指定），
 * 还没算出来的看布局里怎么写。
 */
export function configsOf(
  landings: Landing[],
  personas: ReadonlyMap<string, string | null>,
  written: Written[],
  titleOf: (set: string) => string,
  agentName: (agent: string) => string,
): Config[] {
  const setOf = ({ id, role }: Landing) => {
    const known = personas.get(id);
    if (known !== undefined) return known;
    if (role.kind !== "profile_increment")
      return written.find((t) => t.id === id)?.set ?? null;
    const root = written.find((t) => t.id === role.root);
    return root?.native_profiles?.[role.profile] ?? null;
  };
  const configs = landings.map((landing): Config => {
    const { agent, id, status } = landing;
    const set = setOf(landing);
    const alone = landings.filter((l) => l.agent === agent).length === 1;
    const use = alone ? "" : set === null ? "默认" : titleOf(set);
    const name = use ? `${agentName(agent)} · ${use}` : agentName(agent);
    return { id, agent, set, use, name, off: status.state === "disabled" };
  });
  // 同一家有两份一样用途的，后面带上编号，不然分不清是哪一份。
  return configs.map((config) =>
    configs.some((c) => c !== config && c.name === config.name)
      ? { ...config, name: `${config.name}（${config.id}）` }
      : config,
  );
}
