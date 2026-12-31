import { besides, standStill } from "..";
import { place } from "../visible";
import type { RunReport, Settled } from "./model";

/** An operation that was interrupted before, once the round has found out how it ended. */
export function settledText({
  title,
  publication,
  error,
  given_up,
  undo,
  tightened = [],
  not_tightened: open = [],
}: Settled): string {
  if (given_up)
    return `你放弃的「${title}」其实已经推到私有仓库了，会照常同步到各台电脑。${undo ?? "要撤销，另外做一次相反的操作"}。`;
  const why = error ? `：${error.message}` : "";
  const files = [
    tightened.length &&
      `${tightened.map(place).join("、")} 已经改成只有你的账户能读。`,
    open.length &&
      `${open.map(({ path }) => place(path)).join("、")} 别的账户还能读，到「Agent」里打开它，再写一次就会改好。`,
  ];
  return publication === "published"
    ? `上次中断的「${title}」已经推到私有仓库${why || "，不用重做"}。${files.filter(Boolean).join("")}`
    : `上次中断的「${title}」没有推上去，已经退回到操作之前${why}。还需要的话，重做一次。`;
}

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
  settled,
  apply,
}: RunReport): string {
  const said = settled ? [settledText(settled)] : [];
  if (remote === null)
    said.push("改动都在本机了，但还没有备份：还没有设置私有仓库。");
  else {
    if (pushed)
      said.push(
        `已经推到私有仓库${sent ? `，这次推了 ${sent} 次提交` : ""}。别的电脑要等它自己同步之后才会更新。`,
      );
    else if (!unpushed) said.push("私有仓库里已经是最新的，没有要推送的内容。");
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
    said.push(`这台电脑上写好了 ${apply.applied.length} 项改动。`);
  if (apply?.unreachable?.length)
    said.push(
      `有 ${standStill(apply.unreachable, apply.held).size} 份配置没有更新，原因写在上面，${besides(apply.unreachable)}。`,
    );
  const stopped = new Set(apply?.stopped?.map((s) => s.what));
  for (const what of stopped)
    said.push(`${what}，这次没有写它，怎么处理写在「Agent」里那一份下面。`);
  return said.join("");
}
