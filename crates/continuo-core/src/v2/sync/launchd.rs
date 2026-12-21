//! Optional launchd job (`packaging/launchd/`). The template has placeholders only; local paths
//! are filled here and the result stays on this machine.
use crate::{v2::contract::Code, Result};
use std::path::Path;

pub const TEMPLATE: &str =
    include_str!("../../../../../packaging/launchd/dev.continuo.sync.plist.template");

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn absolute(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .filter(|t| !t.contains('\0') && !t.contains('\n'))
        .ok_or_else(|| Code::OutOfScope.err("the path is not plain UTF-8"))?;
    if !path.is_absolute() {
        return Err(Code::OutOfScope.err("launchd needs absolute paths"));
    }
    Ok(escape(text))
}

/// The job for `program` (the installed CLI) logging under `log_dir`.
pub fn render(template: &str, program: &Path, log_dir: &Path) -> Result<String> {
    Ok(template
        .replace("__CONTINUO__", &absolute(program)?)
        .replace("__LOG_DIR__", &absolute(log_dir)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_background_only_and_path_free() {
        for needle in [
            "<string>--background</string>",
            "<integer>300</integer>",
            "<key>RunAtLoad</key>",
            "<key>GIT_TERMINAL_PROMPT</key>\n    <string>0</string>",
            "<key>GIT_ASKPASS</key>",
        ] {
            assert!(TEMPLATE.contains(needle), "{needle}");
        }
        assert!(!TEMPLATE.contains("/Users/"));
        let args = TEMPLATE
            .split("<key>ProgramArguments</key>")
            .nth(1)
            .and_then(|r| r.split("</array>").next())
            .unwrap();
        assert_eq!(args.matches("<string>").count(), 3, "no approval flags");
        let job = render(
            TEMPLATE,
            Path::new("/opt/continuo & co/bin/continuo"),
            Path::new("/var/log/c"),
        )
        .unwrap();
        assert!(job.contains("<string>/opt/continuo &amp; co/bin/continuo</string>"));
        assert!(job.contains("/var/log/c/sync.err.log"));
        assert!(!job.contains("__"));
        assert!(render(TEMPLATE, Path::new("continuo"), Path::new("/l")).is_err());
    }
}
