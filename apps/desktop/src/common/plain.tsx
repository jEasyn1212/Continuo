import { effectName } from "./effects";
import { Fold } from "./Fold";
import { PathText } from "./PathText";
import { oneLine, place } from "./visible";

/**
 * Core also writes for whoever reads a terminal: operation names, parameters, flags, or English
 * for a developer. What a page says instead; `$1` is what core named. Sentences not listed are
 * for people already.
 */
const WORDS: [RegExp, string][] = [
  [
    /（(?:命令行是[^）]*|(?:secret|local|sync)\.[a-z_]+(?: 的 `[a-z_]+`)?(?:、(?:secret|local|sync)\.[a-z_]+)*)）/g,
    "",
  ],
  // Which field of the answer says it.
  [/`items` 里(?=有)/g, ""],
  [/`links` 里的链接/g, "有链接"],
  [/，?先用 local\.reclaim 决定怎么处理/g, "，先决定怎么处理它"],
  [
    /；确定不要了，就对落点 .+? 选「不再管理这一处」.*$/,
    "；不要了就选「不再管理这一处」，文件和链接都不动",
  ],
  [/^(处理好以后)，对落点 .+? 再写入一次，/, "$1点「刷新」，"],
  [
    /想连这一条一起拿掉，就对落点 .+? 再写入一次；/,
    "想连这一条一起拿掉，就在「本机应用」页移除它；",
  ],
  [/，请先用 local\.takeover_revert 完成退回/g, "，先把退回做完"],
  [/（终端里 chmod 600 [^）]*）/g, ""],

  [/密钥 \[([^\]]*)\]/g, "密钥 $1"],
  [/(?:密钥 )?import-[0-9a-f]{8,}(?:, import-[0-9a-f]{8,})* ?/g, "导入的密钥"],

  // The tools a takeover replaces, and what else it asks for.
  [
    /停止在终端手动运行 `me sync`。.*$/,
    "不要再在终端运行 me sync。它会把旧内容写回来，那时 Continuo 会报警，并先停下受影响的落点。",
  ],
  [
    /停止点击 my-hub App 中的「同步」按钮.*$/,
    "不要再点 my-hub 里的「同步」按钮，它会把旧内容写回来。my-hub 本身照常运行。",
  ],
  [
    /停止手动运行 `link-skills`.*$/,
    "不要再运行 link-skills，技能以后由 Continuo 安装。",
  ],
  [
    /停止手动运行 `link-rules`.*$/,
    "不要再运行 link-rules，规则以后由 Continuo 写。它以前要是在 Hermes 的 memories/USER.md 里留过一段规则，要你自己删掉。",
  ],
  [
    /停止运行 `sync-all`.*$/,
    "不要再运行 sync-all，它会用旧的技能和规则盖掉现在的。",
  ],
  [
    /^Hermes 自动记忆目录.*$/,
    "Hermes 自己的记忆，Continuo 不读也不写。旧工具以前要是在 memories/USER.md 里留过一段规则，要你自己删掉。",
  ],
  [
    /^未在真实运行中的 Claude Code 会话上.*$/,
    "Claude Code：没有在开着的会话里试过它会不会自己读到新内容。接管后请重新打开会话，看一眼对不对。",
  ],
  [
    /^仅对清单核验版本 .*真实 Codex 进程.*$/,
    "Codex：没有在真实的 Codex 里看过它读共用技能和各个配置档。接管后请打开它，看一眼对不对。",
  ],
  [
    /^Hermes 自动记忆零读零写；.*$/,
    "Hermes：没有在开着的 Hermes 里试过它会不会自己读到新内容。接管后请重新打开它，看一眼对不对。",
  ],
  [
    /^me sync、my-hub 同步按钮、.*为手动入口.*$/,
    "旧的同步工具要你自己停用，Continuo 关不掉它们。它们再写回来时，Continuo 会报警，并先停下受影响的落点。",
  ],

  // An import.
  [/^需提供来源锁$/, "这是第三方技能，要先补上它的来源"],
  [/^第三方来源锁和快照需确认$/, "这是第三方技能，看过来源和里面的内容再导入"],
  [/^(同名但内容不同，请分别)选择 ID$/, "$1取一个编号"],
  [/^(目标已存在，请选择其他) ID，/, "这个编号已经有了，请换一个，"],
  [
    /^未声明字段保留在原生文件$/,
    "有几项设置 Continuo 不认识，留在原来的文件里",
  ],
  [
    /^缺少可核验的来源锁和检出，不能作为自有技能导入$/,
    "查不到它的来源，所以不能当成你自己的技能导入",
  ],
  [
    /^未完成导入，旧链接和旧快照保持原样$/,
    "这一项还没有导入完，原来的链接和内容都没动",
  ],
  [
    /^未解析的密钥引用，需本机重新配置$/,
    "里面用到的一个密钥找不到，要在这台电脑上重新填",
  ],
  [
    /^contains secret handle\(s\) requiring review$/,
    "里面有密钥，要逐个选怎么处理",
  ],
  [
    /^native fields left in place: (.+)$/,
    "这些设置 Continuo 不认识，留在原来的文件里：$1",
  ],

  // Landings of a takeover, which are named in front of the sentence.
  [/，整批停在预览/g, ""],
  [/^落点 `?(\S+?)`? 已在本机停用，无法整批接管$/, "它在这台电脑上停用了"],
  [/^落点 `?(\S+?)`? 缺少必需变量：(.+)$/, "还有几项没填：$2"],
  [/^落点 `?(\S+?)`? (?:被阻断|停着)：/, ""],
  [/^落点 `?(\S+?)`? 用到的变量/, "用到的变量"],
  [/^落点 `?\S+?`?（(.+?)）现在接管不了：/, "$1 现在接管不了："],
  [/^落点根目录校验失败：.*$/, "它的目录现在用不了"],
  [/^缺少必需的 agent 落点：[^。]+。(.+)$/, "$1"],
  [/^缺少必需的 agent 落点：([^。]+)$/, "布局里没有 $1，接管要有它"],
  [/^接管计划没有任何可用落点$/, "布局里没有一个落点现在能用"],

  // What an agent cannot do, and why a landing stops.
  [
    /^no native skills directory; .*$/,
    "这个 agent 没有技能目录，改成在常驻的文字里放一行索引",
  ],
  [
    /^personas and native profiles are not declared .*$/,
    "这个 agent 不分人格和配置档",
  ],
  [/^on-demand notes are not declared .*$/, "这个 agent 不支持按需读的文字"],
  [
    /^persona instructions require a native_profile.*$/,
    "人格的内容要写进单独的配置档，这里没有，所以没写",
  ],
  [/^skills are not declared .*$/, "这个 agent 不支持技能"],
  [
    /^(skills write directory|MCP file) requires a native_profile$/,
    "它要写进单独的配置档，这里没有，所以没写",
  ],
  [
    /^requested skill install mode is not supported .*$/,
    "这个 agent 不支持这种技能装法",
  ],
  [
    /^the note contains a Continuo block marker line$/,
    "文字里有一行和 Continuo 用的标记一样，改掉那一行才能写",
  ],
  [/^MCP servers are not declared .*$/, "这个 agent 不支持 MCP 连接"],
  [
    /^plain HTTP headers are not declared .*$/,
    "这个 agent 的连接不能加普通的请求头",
  ],
  [
    /^this agent has no supported MCP `cwd` field.*$/,
    "这个 agent 的连接不能指定工作目录",
  ],
  [
    /^inline stdio `env` map is not declared .*$/,
    "这个 agent 的连接不能直接写环境变量",
  ],
  [
    /^no trusted adapter plugin installed for `(.+)`$/,
    "这台电脑上还没有能管理 $1 的适配器",
  ],
  [
    /^a persona would be written into an instruction file .*$/,
    "这个 agent 的所有配置都读同一份文字，不能只给一个人格用。要在布局里按配置档分开",
  ],
  [/^target options .*$/, "布局里给它写的选项用不了"],
];
const CHINESE = /[\u4e00-\u9fff]/;
const HOME =
  /\/(?:Users|home)\/[^/\s，。；：、（）「」]+(?=\/|$|[\s，。；：、（）「」])/g;

/** `raw` is what core said, where the page's words leave something out that may be asked for. */
export function plain(text: string): { text: string; raw?: string } {
  const said = oneLine(text);
  const kinds = /^contains ([a-z_]+(?:, [a-z_]+)*)$/.exec(said)?.[1];
  if (kinds)
    return {
      text: `里面有${kinds.split(", ").map(effectName).join("、")}，看过再决定`,
    };
  const words = WORDS.reduce((s, [from, to]) => s.replace(from, to), said)
    // Names in the way a terminal quotes them; a command an agent runs keeps its marks.
    .replace(/(?<!!)`([^`…]+)`/g, "$1");
  if (!CHINESE.test(words))
    return { text: "这里有一处用不了，原因在「详细」里", raw: said };
  // `说法: english detail`, or a sentence for a developer after it.
  const [, head, rest] =
    /^([^:]*[\u4e00-\u9fff][^:]*): (.+)$/.exec(words) ??
    /^(.*[\u4e00-\u9fff].*)：([A-Za-z][\w'`-]*(?: [\x21-\x7e]+){2,})$/.exec(
      words,
    ) ??
    [];
  if (head) return { text: head, raw: rest };
  return said.includes("（终端里 ")
    ? { text: words, raw: said }
    : { text: words };
}
/** The same as one string, for a place that takes no markup. */
export const plainText = (text: string) =>
  plain(text).text.replace(HOME, (path) => place(path));

// An address is not a path, and neither is what a sentence names in brackets.
const PATH =
  /((?<![\w.:/~「-])~?\/[^\s/，。；：、（）「」]+(?:\/[^\s/，。；：、（）「」]+)+)/;
/** What core said, in the page's words, each path as the pages show it. */
export function Said({ text }: { text: string }) {
  const { text: said, raw } = plain(text);
  return (
    <>
      {said
        .split(PATH)
        .map((part, at) => (at % 2 ? <PathText key={at} path={part} /> : part))}
      {raw && <Fold title="详细">{raw}</Fold>}
    </>
  );
}

interface Using {
  id: string;
  entry?: string;
}
/** An import names its secrets by itself; people know them by the connections that use them. */
export function secretName(
  id: string,
  uses: Using[] | undefined,
  nameOf: (kind: "mcp", id: string) => string,
): string {
  if (!/^import-[0-9a-f]{8,}$/.test(id)) return oneLine(id);
  const all = [
    ...new Set(
      uses?.flatMap((use) =>
        use.id === id && use.entry ? [nameOf("mcp", use.entry)] : [],
      ),
    ),
  ];
  if (!all.length) return "导入的密钥";
  const more = all.length > 2 ? ` 等 ${all.length} 条连接` : "";
  return `导入的密钥 · 用在 ${all.slice(0, 2).join("、")}${more}`;
}
