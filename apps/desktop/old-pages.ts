import type { Plugin } from "postcss";

/** 三页时代的样式。它们写在全局选择器上（button、main、h1），会盖到新页面。 */
const OLD =
  /\/src\/(style|library\/library|machine\/machine|sync\/sync|onboarding\/onboarding)\.css$/;

/**
 * 旧页面的样式只作用于 `.old` 里面。旧的 css 文件一个字不用改：旧页面都换掉以后，连同这个文件
 * 一起删掉就行。`:where` 不加优先级，所以旧页面里谁盖过谁和原来一样。
 */
export const oldPages: Plugin = {
  postcssPlugin: "old-pages",
  Rule(rule) {
    if (!OLD.test(rule.source?.input.file ?? "")) return;
    if (
      rule.parent?.type === "atrule" &&
      /keyframes$/.test((rule.parent as { name?: string }).name ?? "")
    )
      return;
    const next = rule.selectors.map(inside);
    if (next.join() !== rule.selectors.join()) rule.selectors = next;
  },
};

export function inside(selector: string): string {
  if (selector.includes(".old")) return selector;
  const dark = /^:root\[data-theme="dark"\]\s*(.*)$/s.exec(selector);
  if (dark)
    return dark[1]
      ? `:root[data-theme="dark"] :where(.old) ${dark[1]}`
      : ':root[data-theme="dark"] .old';
  if (/^(:root|html|body)$/.test(selector)) return ".old";
  return `:where(.old) ${selector}`;
}
