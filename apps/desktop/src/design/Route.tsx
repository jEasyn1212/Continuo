import type { ReactNode } from "react";
import { Icon } from "./Icon";

export interface Stop {
  /** 是什么：密钥名、文件、程序、网址。 */
  what: ReactNode;
  /** 一个必须知道的事实。 */
  fact: ReactNode;
  mono?: boolean;
  /** 从网上下载并运行的代码：这一站是红的。 */
  risk?: boolean;
}
/** 密钥会走到哪：从上到下一站一站。五个事实一个都不能少，见 docs/interface-design.md。 */
export const Route = ({ stops }: { stops: Stop[] }) => (
  <ol className="route">
    {stops.map(({ what, fact, mono, risk }, index) => (
      <li key={index} className={risk ? "risk" : undefined}>
        <p className={mono ? "stop mono" : "stop"}>{what}</p>
        <p className="what">{fact}</p>
      </li>
    ))}
  </ol>
);
/** 几条一起处理时，每条压成一行。 */
export const RouteLine = ({ stops }: { stops: ReactNode[] }) => (
  <p className="hop">
    {stops.map((stop, index) => (
      <span key={index} className="line">
        {index > 0 && <Icon name="right" size="s" />}
        {stop}
      </span>
    ))}
  </p>
);
