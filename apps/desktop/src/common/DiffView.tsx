/** The unified diff the service sends (`FileSummary.diff`), already screened for credentials. */
export function DiffView({ diff }: { diff: string }) {
  const all = diff.replace(/\n$/, "").split("\n");
  // The `---`/`+++` header repeats the path; a removed line may look just like it.
  const lines = all.slice(
    Math.max(
      all.findIndex((l) => l.startsWith("@@")),
      0,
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
