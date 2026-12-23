# Optional launchd job

`dev.continuo.sync.plist.template` runs `continuo sync --background` at load and then every
5 minutes. It is optional: while it is open, the App already does the same when it starts,
every 5 minutes and about 30 seconds after a save, once the person has read what is applied
without asking. Installing this job is the person's own decision, so the job does not wait for
that.

- The job is a background caller. It fetches, merges, and applies plain text automatically
  under `auto_apply = "text"`. Everything else stays frozen until someone confirms it in the
  App or an interactive CLI. It never approves on the person's behalf, and it does not pop up
  the offline summary; it only records it.
- Git runs without prompts (`GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=/usr/bin/true`). Expired
  credentials make the fetch fail and back off. They never open a dialog.
- The template holds placeholders only. Fill it with
  `continuo_core::v2::sync::launchd::render(template, program, log_dir)`, which takes absolute
  paths and escapes them. Then place it in `~/Library/LaunchAgents/` on this machine. Never
  commit the filled file: it contains local paths.
