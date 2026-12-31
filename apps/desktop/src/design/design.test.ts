import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

/*
 * 颜色、字号、行高、圆角、间距只能在 tokens.css 里写数，别处一律用变量。宽和高可以写数：
 * 那是一个东西自己的尺寸，不是整套的节奏。
 */
const SRC = path.resolve(import.meta.dirname, "..");
const files = ["design", "pages", "shell"].flatMap((folder) =>
  readdirSync(path.join(SRC, folder), { recursive: true, encoding: "utf8" })
    .map((name) => path.join(folder, name))
    .filter((name) => /\.(css|tsx)$/.test(name) && !/\.test\./.test(name)),
);
const read = (name: string) => readFileSync(path.join(SRC, name), "utf8");

const COLOR =
  /#[0-9a-f]{3,8}\b|\b(?:rgb|hsl|hwb|lab|lch|oklab|oklch|color)a?\(|\b(?:white|black|red|blue|green|gray|grey)\b/i;
const LENGTH = /(?<![\w.-])-?(?:\d*\.)?\d+(?:px|r?em|pt|ch|vh|vw|%)/;
const RHYTHM =
  /^(?:font(?:-size)?|line-height|border-radius|border(?:-\w+){2}-radius|padding(?:-[\w-]+)?|margin(?:-[\w-]+)?|(?:row-|column-)?gap)$/;

/** 一段 css 里写死的地方，每处写成「属性: 值」。 */
function hardCoded(css: string): string[] {
  const plain = css
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/url\([^)]*\)/g, "");
  return [...plain.matchAll(/(?<=[{;\s])([\w-]+)\s*:\s*([^;{}]+)(?=[;}])/g)]
    .map(([, name, value]) => [name, value.trim()] as const)
    .filter(
      ([name, value]) =>
        COLOR.test(value) || (RHYTHM.test(name) && LENGTH.test(value)),
    )
    .map(([name, value]) => `${name}: ${value}`);
}

it("只有 tokens.css 里写着颜色、字号、圆角和间距的数", () => {
  const css = files.filter(
    (name) => name.endsWith(".css") && name !== "design/tokens.css",
  );
  expect(css.length).toBeGreaterThan(8);
  expect(
    css.flatMap((name) => hardCoded(read(name)).map((at) => `${name}  ${at}`)),
  ).toEqual([]);
});

it("组件里的 style 也不写死", () => {
  const styles =
    /\b(?:color|background(?:Color)?|borderColor|font(?:Size)?|lineHeight|borderRadius|(?:row|column)?[gG]ap|(?:padding|margin)\w*)\s*:\s*["'`\d-]/;
  const found = files
    .filter((name) => name.endsWith(".tsx"))
    .flatMap((name) =>
      [
        ...read(name).matchAll(
          /style=\{\{[\s\S]*?\}\}|satisfies CSSProperties/g,
        ),
      ]
        .filter(([style]) => styles.test(style) || COLOR.test(style))
        .map(([style]) => `${name}  ${style}`),
    );
  expect(found).toEqual([]);
});

it("每个用到的变量都有，深色和浅色一样齐", () => {
  const tokens = read("design/tokens.css");
  const [light, dark] = tokens.split(':root[data-theme="dark"]');
  const names = (css: string) =>
    new Set([...css.matchAll(/(--[\w-]+)\s*:/g)].map(([, name]) => name));
  const known = names(light);
  for (const name of names(dark)) expect(known).toContain(name);
  // 浅色里凡是颜色的，深色都要有自己的值。
  const colors = [...light.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)]
    .filter(([, , value]) => /^(#|rgb\()/.test(value.trim()))
    .map(([, name]) => name);
  for (const name of colors) expect(names(dark)).toContain(name);

  const own = files
    .filter((name) => name.endsWith(".tsx") || name.endsWith(".css"))
    .map(read)
    .join("\n");
  const local = new Set([
    ...names(own),
    ...[...own.matchAll(/"(--[\w-]+)"/g)].map(([, name]) => name),
  ]);
  const used = new Set(
    [...own.matchAll(/var\((--[\w-]+)/g)].map(([, name]) => name),
  );
  expect([...used].filter((n) => !known.has(n) && !local.has(n))).toEqual([]);
});

it("查得出写死的数", () => {
  expect(
    hardCoded(".a { color: #fff; padding: 0 var(--s1) 3px; width: 12px }"),
  ).toEqual(["color: #fff", "padding: 0 var(--s1) 3px"]);
  expect(
    hardCoded(".a { margin: 0 calc(-1 * var(--s2)); line-height: 1 }"),
  ).toEqual([]);
});
