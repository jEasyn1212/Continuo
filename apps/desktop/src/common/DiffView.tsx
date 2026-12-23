/** What a run of changed lines takes away comes before what it adds, as people know it. */
function ordered(lines: string[]): string[] {
  const out: string[] = [];
  let added: string[] = [];
  let last = out;
  for (const line of lines) {
    // `\ No newline at end of file` belongs to the line above it.
    if (line.startsWith("+")) last = added;
    else if (!line.startsWith("\\")) {
      if (!line.startsWith("-")) {
        out.push(...added);
        added = [];
      }
      last = out;
    }
    last.push(line);
  }
  return [...out, ...added];
}

/** The unified diff the service sends (`FileSummary.diff`), already screened for credentials. */
export function DiffView({ diff }: { diff: string }) {
  const all = diff.replace(/\n$/, "").split("\n");
  // The `---`/`+++` header repeats the path; a removed line may look just like it.
  const lines = ordered(
    all.slice(
      Math.max(
        all.findIndex((l) => l.startsWith("@@")),
        0,
      ),
    ),
  );
  return (
    <pre className="diff" aria-label="文件差异" tabIndex={0}>
      {lines.map((line, index) => {
        const kind = line.startsWith("@@")
          ? "place"
          : line.startsWith("+")
            ? "added"
            : line.startsWith("-")
              ? "removed"
              : "same";
        return (
          <span key={index} className={`diff-${kind}`}>
            {kind === "place" ? "⋯" : line || " "}
          </span>
        );
      })}
    </pre>
  );
}
