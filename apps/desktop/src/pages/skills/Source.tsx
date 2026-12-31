import { useState, type ReactNode } from "react";
import {
  BranchNote,
  ErrorNotice,
  oneLine,
  ServiceError,
  useConnection,
  visible,
} from "../../common";
import type { Item } from "../../data";
import { Button, Facts, Field, Fold, Modal, Reused } from "../../design";
import type { Pin } from "../../common/entry/types";
import {
  branchText,
  hasNew,
  look,
  recorded,
  repoName,
  short,
  type Look,
} from "./updates";

const SAFE = "现在用的版本没有动，照常能用。";

/** 一个别人写的技能来自哪里，跟哪个分支；点了才去看有没有新版本。 */
export function Source({
  row,
  pins,
  onClose,
  onFound,
}: {
  row: Item;
  pins: Pin[];
  onClose: () => void;
  /** 有新的，去看改了什么。 */
  onFound: () => void;
}) {
  const { can } = useConnection();
  const follows = recorded(pins);
  const [branch, setBranch] = useState(follows ?? "");
  const [asking, setAsking] = useState(false);
  const [found, setFound] = useState<Look | null>(null);
  const lookable = can("vendor.preview_update");
  const wanted = branch.trim();
  async function ask() {
    setAsking(true);
    setFound(null);
    // 空的是默认分支；和记着的一样就不传，照原来的跟。
    const answer = await look(row, wanted === follows ? undefined : wanted);
    setAsking(false);
    if (hasNew(answer)) onFound();
    else setFound(answer);
  }
  return (
    <Modal
      title={`${oneLine(row.title)} 的来源`}
      onCancel={onClose}
      actions={
        <>
          <Button onClick={onClose}>关掉</Button>
          {lookable === "ready" && (
            <Button
              kind="pri"
              data-autofocus
              disabled={asking}
              onClick={() => void ask()}
            >
              {asking ? "正在看…" : "看有没有新版本"}
            </Button>
          )}
        </>
      }
    >
      {pins.map((pin) => (
        <Facts
          key={pin.variant}
          items={[
            pins.length > 1 && [
              "哪一份",
              pin.variant === "default"
                ? "一般 agent 用的"
                : `给 ${oneLine(pin.variant)} 的`,
            ],
            [
              "作者的仓库",
              <span className="mono">{oneLine(repoName(pin.repo))}</span>,
            ],
            pin.subdir !== "." && [
              "里面的文件夹",
              <span className="mono">{oneLine(pin.subdir)}</span>,
            ],
            [
              "现在的版本",
              <span className="mono" title={oneLine(pin.commit)}>
                {oneLine(short(pin.commit))}
              </span>,
            ],
            [
              "许可",
              pin.license === "UNKNOWN"
                ? "作者没写，能不能用要问作者"
                : oneLine(pin.license),
            ],
          ]}
        />
      ))}
      {lookable === "ready" ? (
        <Field
          label="跟哪个分支"
          note="空着是作者的默认分支。换了分支，更新以后会记住"
        >
          <input
            className="in mono"
            aria-label="分支"
            value={branch}
            disabled={asking}
            spellCheck={false}
            autoCapitalize="off"
            onChange={(event) => {
              setBranch(event.target.value);
              setFound(null);
            }}
          />
        </Field>
      ) : (
        <p className="sub">
          {lookable === "off"
            ? "看新版本要联网和读这台电脑的配置，这个网页没开。到 App 里看，或者重启 Continuo Web 并加上 --allow-admin --allow-network。"
            : "这个版本还不能看有没有新版本。"}
        </p>
      )}
      {asking && (
        <p className="sub" role="status">
          正在从作者那里拉取，慢的时候要几分钟。{SAFE}
        </p>
      )}
      {found?.error !== undefined && (
        <Unreachable look={found} follows={follows} />
      )}
      {found?.update && (
        <p role="status">
          没有新的，作者的{oneLine(branchText(wanted))}上就是这一版。
        </p>
      )}
    </Modal>
  );
}

const Mention = () => (
  <Reused>
    <BranchNote />
  </Reused>
);
/** 换成跟这个分支以前要知道的。 */
export const Following = ({
  branch,
  follows,
}: {
  branch: string;
  follows: string | undefined;
}) => (
  <>
    <p>
      以后看新版本就跟作者的{oneLine(branchText(branch))}
      {follows !== undefined && `，原来跟的是${oneLine(branchText(follows))}`}。
    </p>
    {branch && <Mention />}
  </>
);

/** 没看成：不管为什么，现在用的都没动。 */
export function Unreachable({
  look: { error, branch },
  follows,
  children,
}: {
  look: Look;
  follows: string | undefined;
  children?: ReactNode;
}) {
  const code = error instanceof ServiceError ? error.code : "";
  const on = branch ?? follows;
  const said = {
    git_failed: [
      "拉不到作者的仓库",
      on
        ? `可能是网络不通、没有访问权限，或者那边没有${oneLine(branchText(on))}。`
        : "可能是网络不通、没有访问权限，或者仓库已经不在了。",
    ],
    not_found: [
      "作者那边没有这个技能了",
      "它可能改名、移走或者删掉了，这一版没法用来更新。",
    ],
  }[code];
  if (!said)
    return (
      <Reused>
        <ErrorNotice error={error} />
        <p className="sub">{SAFE}</p>
        {children}
      </Reused>
    );
  return (
    <div className="block" role="alert">
      <p className="strong">{said[0]}</p>
      <p className="mid">
        {said[1]}
        {SAFE}
      </p>
      <Fold title="排查信息">
        <pre className="src">
          {visible(`${(error as ServiceError).message} (${code})`)}
        </pre>
      </Fold>
      {children}
    </div>
  );
}
