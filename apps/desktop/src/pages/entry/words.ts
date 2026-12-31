import { asksAfterwards, effectName, waitsForAgent } from "../../common";
import type { Class, Kind, Reason, Use } from "../../common/entry/types";
import { validId } from "../../common/entry/words";

/** 一类东西在话里怎么叫。 */
export const KIND: Record<Kind, string> = {
  note: "提示词",
  skill: "技能",
  mcp: "连接",
};
export const FATE: Record<Class, string> = {
  auto: "会自动写进",
  confirm: "先等你决定",
  ask: "会先问你",
  pause: "先不写",
};
const REASONS: Record<string, string> = {
  off: "这台电脑关掉了自动写进",
  pinned: "这台电脑上撤回过它",
  own: "那里已经有 agent 自己的内容，先不动它",
  hand_edit: "那个文件在外面被改过",
  double_edit: "两台电脑都改过它",
  layout: "这份配置还没写进去过，或者刚变过",
  not_granted: "要用的密钥还没允许",
  no_answer: "这次没有问到 agent 的版本",
  version_unknown: "认不出 agent 的版本",
  version_unsupported: "不支持 agent 现在的版本",
  unreadable: "它的开头写坏了，读不了，先不写它，agent 里现有的那份不动",
  unisolated: "现在没法单独留住旧版本",
  order: "文字的先后变了，会让其中某一行开始起作用",
  shared: "别的配置也在用同一份，要一起决定",
  summary: "有一批离线时的改动等你先看",
  abandoned: "之前选了不再管它，重新交给 Continuo 才会接着写",
  given_back: "交接已经退回，在 Agent 里再写一次才会接着写",
  not_started: "还没写进去过，先在 Agent 里写一次",
  takeover_lost: "这台电脑的交接记录不见了，先不写",
  written_back: "旧工具又写了它的文件，停掉旧工具、删掉它写的内容以后才写",
};
const reasonText = ({ reason, kind }: Reason) =>
  reason === "effect"
    ? `涉及${effectName(kind ?? "")}`
    : (REASONS[reason] ?? "需要你看一眼");
/** 为什么不是自动写进，一句一个原因。 */
export function reasonTexts(reasons: Reason[]): string[] {
  const then = asksAfterwards({ reasons })
    ? "版本对了以后会先问你"
    : "版本对了以后自动写进";
  return [
    ...new Set(
      reasons.map((one) =>
        waitsForAgent({ reasons: [one] })
          ? `${reasonText(one)}，${then}`
          : reasonText(one),
      ),
    ),
  ];
}

/** 提示词怎么读。 */
export function readText(use: Use, when?: string): string {
  if (use === "always") return "每次对话都读";
  if (use === "manual") return "自己复制着用";
  return when ? `${when}读` : "用到再读";
}

/** 英文名哪里不对；没填、没问题是空的。 */
export function idProblem(id: string, taken: (id: string) => boolean): string {
  if (!id) return "";
  if (!validId(id))
    return "只能用小写字母、数字和短横线，字母开头，最多 64 个字。";
  return taken(id) ? "已经有这个名字了，换一个。" : "";
}

/** 字数：不算空白。 */
export const charCount = (text: string) =>
  [...text.replace(/\s/g, "")].length.toLocaleString("zh-CN");

/** 网页没开保存的权限时，条目页上说的。 */
export const READ_ONLY =
  "网页没开保存的权限，这里只能看。重启 Continuo Web 并加上 --allow-writes --allow-admin 就能改。";
