/*
 * 开头 `---` 里的一项：提示词的标题，技能的「什么时候用」。界面上它就是一个输入框，别的设置一个字
 * 不动。写法特别、一行读不出来的不猜：那时输入框不能改，去改开头的原文。
 */
type Key = "title" | "description";
const LINE: Record<Key, RegExp> = {
  title: /^title:[ \t]*([^\r\n]*?)[ \t]*(\r?\n[ \t][^\r\n]*)?$/m,
  description: /^description:[ \t]*([^\r\n]*?)[ \t]*(\r?\n[ \t][^\r\n]*)?$/m,
};

/** 这一项的字；没写是空的，`null`：写了，但不是一行能读懂的写法。 */
export function valueIn(meta: string, key: Key): string | null {
  const found = LINE[key].exec(meta);
  if (!found) return "";
  const [, value, more] = found;
  if (more?.trim()) return null;
  if (value.startsWith('"')) {
    try {
      const text: unknown = JSON.parse(value);
      return typeof text === "string" ? text : null;
    } catch {
      return null;
    }
  }
  const quoted = /^'((?:[^']|'')*)'$/.exec(value);
  if (quoted) return quoted[1].replaceAll("''", "'");
  return /^['|>&*!{[%@`#?]|^- |: | #|:$/.test(value) ? null : value;
}

/** 写了这一项，但是空着。 */
export const emptied = (meta: string, key: Key) =>
  LINE[key].test(meta) && valueIn(meta, key)?.trim() === "";

/** 换上新的。带引号的写法什么字都装得下。 */
export function withValue(meta: string, key: Key, value: string): string {
  const line = `${key}: ${JSON.stringify(value)}`;
  if (LINE[key].test(meta)) return meta.replace(LINE[key], () => line);
  if (!meta) return line;
  return key === "title" ? `${line}\n${meta}` : `${meta}\n${line}`;
}
