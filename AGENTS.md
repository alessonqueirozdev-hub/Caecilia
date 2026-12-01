# Notes for automated agents

Rules for every AI agent (Claude, Codex, Devin, Cursor and others) and for
every sub-session working in this repository. Where the work stands, what is
open and the owner's other rules are in
[docs/handoff/HANDOFF.md](docs/handoff/HANDOFF.md).

## Rule zero: keep this computer's disk free

This rule comes before every other one.

- **Clean up after every build or test run you finish.** Run `cargo clean`
  (or delete `target/`) in each folder or worktree you built in, as
  long as no other session or build is using that `target/` at that
  moment. If one may be, leave it to whoever is building there and say so. A Rust
  `target/` here easily reaches several gigabytes; a worktree of the
  framework's reached 20 GB.
- **Build lean while you work:**
  `export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only`.
- **When a piece of work ends** (committed, pushed, pull request open), clean
  its `target/`. Remove its worktree once you have checked that nothing
  uncommitted would be lost.
- **Builds that must be kept live on GitHub** (CI artifacts, releases), never
  on the local disk.
- **Check `df -h /` before large builds or parallel sessions.** With less than
  30 GB free, clean first and say so.
- At the end, say in one line what was cleaned and how much space it freed.
