import {
  AgentLabel,
  CopyLine,
  ErrorNotice,
  NotYet,
  Page,
  Panel,
  Reload,
  shellQuote,
  useAgents,
  useConnection,
  useShell,
  type Instance,
} from "../common";
import { Recheck, type EntryProps } from ".";

/** 从这台电脑导入. D2a only searches this machine; the wizard is D2e. */
export function ImportEntry({ onBack, onDone }: EntryProps) {
  const { can } = useConnection();
  const { sync } = useShell();
  const { instances, loading, scanError, reload } = useAgents();
  return (
    <Page
      title="从这台电脑导入"
      actions={
        <button type="button" onClick={onBack}>
          返回
        </button>
      }
    >
      <Panel
        title="这台电脑上的 agent"
        aside={
          can("local.scan") === "ready" && (
            <Reload loading={loading} onClick={reload} />
          )
        }
      >
        {can("local.scan") !== "ready" ? (
          <p className="muted">
            网页没有开启读取本机配置，所以不能查找。重启 Continuo Web 并加上
            --allow-admin，或者打开 Continuo App。
          </p>
        ) : scanError ? (
          <ErrorNotice error={scanError} />
        ) : instances.length ? (
          <ul className="rows">
            {instances.map((instance) => (
              <li key={`${instance.home}#${instance.native_profile ?? ""}`}>
                <AgentLabel
                  agent={instance.agent}
                  landing={instance.native_profile}
                />
                <code>{instance.home}</code>
                {instance.read_only && (
                  <span className="tag warn">
                    {instance.version
                      ? "这个版本只能导入，不能写入"
                      : "认不出版本，只能导入，不能写入"}
                  </span>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p role="status" className="muted">
            {loading ? "正在查找…" : "没有找到能导入的 agent 配置。"}
          </p>
        )}
      </Panel>
      <Panel title="接下来">
        <NotYet>在这里建库、挑选内容和确认导入。</NotYet>
        {sync ? (
          <>
            <p>
              知识库已经建好。现在可以先在终端里导入：先运行下面这行看清单，再把
              --preview 换成 --digest 和清单里的 digest，运行第二次才会导入。
            </p>
            <CopyLine text={importCommand(instances[0])} />
          </>
        ) : (
          <>
            <p>现在可以先在终端里建库。位置和设备名可以自己改：</p>
            <CopyLine text="continuo init --repo ~/continuo-home --device my-mac" />
          </>
        )}
        <Recheck onDone={onDone} />
      </Panel>
    </Page>
  );
}

const importCommand = (instance?: Instance) =>
  `continuo import --agent ${instance?.agent ?? "<agent>"} --root ${
    instance ? shellQuote(instance.home) : "<配置目录>"
  } --preview`;
