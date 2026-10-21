# Air 开发版交付约定

用户已决定：之后直接替换 Air 上固定位置的最新 App，不再为每次更新增加可见的版本目录或重复索取安装许可。

固定位置：`/Users/tu/Applications/Continuo.app`。交付新 Web/CLI 到固定的 `Continuo-support` 目录。沿用既有 `/Users/tu/Applications/Continuo-Demo-0.1.1-6f8b2ad/data`，不复制、覆盖或迁移私人 agent 配置。开发版 App 在本机 plist 记录 CONTINUO_DATA_DIR，重新 ad-hoc 签名，Finder 直接打开也会使用同一数据目录。

先校验传输包和原始 App，再在临时目录展开、设置数据目录和校验签名，原子更换固定 App。已有 App 留隐藏备份供恢复，不强制清除旧交付目录。正常请求旧 App 退出；保留用户未保存内容，不使用强杀。打开固定位置新版，核对实际进程和签名后才能称更新完成。

授权与执行工具的沙箱能力分开：用户已授权连接、测试和安装，不反复询问。若工具仍拒绝工作区外写入或网络，明确报告阻塞和未完成动作，不虚构已部署，不绕过执行环境限制。
