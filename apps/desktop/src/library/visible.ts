/**
 * Characters that act on the display instead of being shown: controls, zero-width and
 * direction characters, invisible fillers and tags. The same list as core's
 * `contract/display.rs`, except that a line break and a tab stay what they are.
 */
const HIDDEN =
  /[\0-\x08\x0b-\x1f\x7f-\x9f\xad\u034f\u061c\u115f\u1160\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e007f}]/gu;

/**
 * Text of a native file, a path or a name, with every such character spelled out (`\r`,
 * `\x1b`, `\u{202e}`), so what a person reads is what is really there.
 */
export function visible(text: string): string {
  return text.replace(HIDDEN, (c) => {
    const code = c.codePointAt(0)!;
    if (c === "\r") return "\\r";
    return code < 0x100
      ? `\\x${code.toString(16).padStart(2, "0")}`
      : `\\u{${code.toString(16)}}`;
  });
}
/** The same for a name or path, which has no line breaks of its own. */
export const oneLine = (text: string) =>
  visible(text).replaceAll("\n", "\\n").replaceAll("\t", "\\t");
/** An absolute path the way people write it: agents only live under the home directory. */
export const place = (path: string) =>
  oneLine(path).replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
