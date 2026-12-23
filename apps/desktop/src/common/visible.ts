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

const LONG = 56;
/**
 * A path that would take several lines, with its middle left out: where it starts and what the
 * file is stay readable. `PathText` shows the whole one on request.
 */
export function shorten(path: string, limit = LONG): string {
  if ([...path].length <= limit) return path;
  const parts = path.split("/");
  const head = parts.slice(0, 2).join("/");
  let tail = parts.at(-1)!;
  for (let at = parts.length - 2; at >= 2; at--) {
    const more = `${parts[at]}/${tail}`;
    if ([...head, ...more].length + 3 > limit) break;
    tail = more;
  }
  const brief = [...`${head}/…/${tail}`];
  const half = Math.floor((limit - 1) / 2);
  return parts.length > 2 && brief.length <= limit
    ? brief.join("")
    : `${brief.slice(0, half).join("")}…${brief.slice(-half).join("")}`;
}
