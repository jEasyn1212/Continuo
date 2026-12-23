/** What both sides of a text have in common, and where they part, in order. */
export type Block = { same: string[] } | { local: string[]; remote: string[] };

/** Beyond this many pairs of lines the middle counts as different as a whole. */
const LIMIT = 4_000_000;

/** Line by line. What is the same at the start and at the end needs no search. */
export function compare(local: string, remote: string): Block[] {
  const a = local.split("\n");
  const b = remote.split("\n");
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (
    end < a.length - start &&
    end < b.length - start &&
    a[a.length - 1 - end] === b[b.length - 1 - end]
  )
    end++;
  const blocks: Block[] = [];
  const same = (lines: string[]) => {
    const last = blocks.at(-1);
    if (!lines.length) return;
    if (last && "same" in last) last.same.push(...lines);
    else blocks.push({ same: [...lines] });
  };
  const differ = (mine: string[], other: string[]) => {
    const last = blocks.at(-1);
    if (!mine.length && !other.length) return;
    if (last && "local" in last) {
      last.local.push(...mine);
      last.remote.push(...other);
    } else blocks.push({ local: [...mine], remote: [...other] });
  };
  same(a.slice(0, start));
  const x = a.slice(start, a.length - end);
  const y = b.slice(start, b.length - end);
  if (x.length * y.length > LIMIT) differ(x, y);
  else {
    // Longest common subsequence: `left[i][j]` lines can still be shared from there on.
    const width = y.length + 1;
    const left = new Uint32Array((x.length + 1) * width);
    for (let i = x.length - 1; i >= 0; i--)
      for (let j = y.length - 1; j >= 0; j--)
        left[i * width + j] =
          x[i] === y[j]
            ? left[(i + 1) * width + j + 1] + 1
            : Math.max(left[(i + 1) * width + j], left[i * width + j + 1]);
    let i = 0;
    let j = 0;
    while (i < x.length && j < y.length)
      if (x[i] === y[j]) {
        same([x[i++]]);
        j++;
      } else if (left[(i + 1) * width + j] >= left[i * width + j + 1])
        differ([x[i++]], []);
      else differ([], [y[j++]]);
    differ(x.slice(i), y.slice(j));
  }
  same(a.slice(a.length - end));
  return blocks;
}
