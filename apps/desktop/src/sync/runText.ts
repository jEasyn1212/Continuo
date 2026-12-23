import { landingsOf } from "../common";
import type { RunReport } from "./model";

/**
 * What a finished round did: what it pushed, what is still only here and whether this machine
 * wrote that down. Never says that another machine is up to date.
 */
export function runText({
  remote,
  pushed,
  sent,
  unpushed,
  recorded,
  apply,
}: RunReport): string {
  const said: string[] = [];
  if (remote === null)
    said.push("改动都在本机了，但还没有备份：还没有设置私有仓。");
  else {
    if (pushed)
      said.push(
        `已经推到私有仓${sent ? `，这次推了 ${sent} 次提交` : ""}。别的电脑要等它自己同步之后才会更新。`,
      );
    else if (!unpushed) said.push("私有仓里已经是最新的，没有要推送的内容。");
    if (unpushed)
      said.push(
        `${pushed ? "" : "这次没有推送。"}同步期间本机又存了新内容，还有 ${unpushed} 次提交没推，再同步一次就会推上去。`,
      );
    if (recorded === false)
      said.push(
        "本机没来得及记下这次推送，下次同步会自动补记，在那之前页面上没推的次数会偏多。",
      );
  }
  if (apply?.applied?.length)
    said.push(`本机应用了 ${apply.applied.length} 项改动。`);
  if (apply?.unreachable?.length)
    said.push(
      `有 ${landingsOf(apply.unreachable)} 个落点没有更新，原因写在上面，别的都正常。`,
    );
  const stopped = new Set(apply?.stopped?.map((s) => s.what));
  for (const what of stopped)
    said.push(`${what}，这次没有写它，怎么处理见「等你处理」。`);
  return said.join("");
}
