import type { RunReport } from "./model";

/** What a finished round did. Never says that another machine is up to date. */
export function runText({ remote, pushed, apply }: RunReport): string {
  const sent =
    remote === null
      ? "改动都在本机了，但还没有备份：还没有设置私有仓。"
      : pushed
        ? "已经推到私有仓。别的电脑要等它自己同步之后才会更新。"
        : "私有仓里已经是最新的，没有要推送的内容。";
  return apply?.applied?.length
    ? `${sent}本机应用了 ${apply.applied.length} 项改动。`
    : sent;
}
