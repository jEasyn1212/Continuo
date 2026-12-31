import { DiffView, PathText, visible } from "../common";
import { Unseen } from "../common/sync/change";
import { CHANGES, UNAVAILABLE, type FileChange } from "../common/sync/model";

/** File by file, what a decision or an apply changes. */
export function Changes({
  changes,
  missing,
}: {
  changes?: FileChange[] | null;
  missing: string;
}) {
  if (!changes) return <Unseen>{missing}</Unseen>;
  return changes.map((file) => (
    <div key={file.path} className="sync-file">
      <p>
        <span className={file.change === "remove" ? "tag warn" : "tag"}>
          {CHANGES[file.change]}
        </span>{" "}
        <PathText path={file.path} />
      </p>
      {file.diff ? (
        <DiffView diff={visible(file.diff)} />
      ) : (
        !file.unavailable && <p className="muted">这个文件的内容这里不显示。</p>
      )}
      {file.unavailable && (
        <p className="warn-text">{UNAVAILABLE[file.unavailable]}</p>
      )}
    </div>
  ));
}
