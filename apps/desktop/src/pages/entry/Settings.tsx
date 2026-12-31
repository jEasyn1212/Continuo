/** 正文上面展开的那一块：`---` 里的设置，一行一项的原文。 */
export const Settings = ({
  meta,
  note,
  disabled,
  onChange,
}: {
  meta: string;
  note: string;
  disabled: boolean;
  onChange: (meta: string) => void;
}) => (
  <label className="strip top">
    <span className="sub">开头的设置</span>
    <span className="grow">
      <textarea
        className="area mono"
        aria-label="开头的设置"
        rows={Math.min(8, meta.split("\n").length + 1)}
        value={meta}
        disabled={disabled}
        spellCheck={false}
        onChange={(event) => onChange(event.target.value)}
      />
      <span className="sub small">{note}</span>
    </span>
  </label>
);
