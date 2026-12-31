/*
 * 提示词开头 `---` 里的标题。界面上标题就是一个输入框，别的设置一个字不动。写法特别、一行读不出来
 * 的不猜：那时标题框不能改，去改开头的原文。
 */

const LINE = /^title:[ \t]*([^\r\n]*?)[ \t]*(\r?\n[ \t][^\r\n]*)?$/m;

/** 标题；没写是空的，`null`：写了，但不是一行能读懂的写法。 */
export function titleIn(meta: string): string | null {
  const found = LINE.exec(meta);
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

/** 换上新标题。带引号的写法什么字都装得下。 */
export function withTitle(meta: string, title: string): string {
  const line = `title: ${JSON.stringify(title)}`;
  if (LINE.test(meta)) return meta.replace(LINE, () => line);
  return meta ? `${line}\n${meta}` : line;
}
