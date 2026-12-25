# Contributing

**English** · [Русский](CONTRIBUTING.ru.md)

Thanks for helping! Bug reports, ideas and pull requests are welcome.

## Reporting a bug or suggesting a feature

Use the [GitHub forms](https://github.com/scroger/mkx-hub/issues/new/choose). See [reporting a problem](README.md#bugs-and-ideas) for reproduction steps and local reports.

Labels: `bug`, `enhancement`, `question`; `needs-triage` — not reviewed yet, `confirmed` —
reproduced / accepted, `duplicate`, `wontfix`. Security issues — please use *Report a
vulnerability* on the Security tab instead of a public issue.

## Pull requests

1. Fork, create a branch from `main`.
2. Keep the change focused; describe *why* in the PR.
3. Before pushing:
   ```
   cargo fmt --all
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```
4. For user-visible changes, add a line to the `Unreleased` section (create it if missing) of both
   [CHANGELOG.md](CHANGELOG.md) and [CHANGELOG.ru.md](CHANGELOG.ru.md).
5. Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/)
   (`feat: …`, `fix: …`, `docs: …`).

## Rules

- **Keep the launcher and overlay in sync.** Any design change to either interface
  must be reflected in the other in the same PR. Use the shared theme for colors,
  typography, dimensions, spacing and animations. Attach paired screenshots of the
  same states at 100% and 200% scale. Check transitions in both interfaces when
  changing animations.
- **Prioritize performance.** Compare frame times, input latency, memory use and build
  size under the same conditions. A modest increase in memory or size is acceptable
  for a measured speedup. The EXE, ASI and bundled loader together must fit within 37 MiB before compression.

- **Your own code only.** Do not copy code from other projects, including other MKX mods.
  New dependencies must have a GPL-3.0-compatible license (checked by `cargo-deny` in CI).
- **Fair play.** Avoid live advice about how to counter an opponent. Never change
  game statistics, rankings or online match settings.
- **Protect player data.** Never replace game files or edit game saves.
  Only connect the game module to the supported MKX build.
- **No new network access** (beyond updates) without a prior discussion in an issue.

By contributing you agree that your contribution is licensed under GPL-3.0-or-later.
