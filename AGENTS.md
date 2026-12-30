# Plume

- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the layout, the rules and the checks, and [Design notes](docs/design-notes.md) for formats and their reasons.
- Keep original manuscript bytes and historical snapshots intact. Bind edits, alignment and approvals to exact revisions. Leave ambiguous identity matches explicit.
- Use synthetic fixtures in the repository. Keep private manuscripts, credentials and provider calls out of tests.
- Keep subscription inference behind the documented provider eligibility and consent gates. Require separate author approval for metered execution and scope external-client access explicitly. See [AI connections](docs/ai-connections.md).
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` and `node --test apps/desktop/tests/*.test.mjs` after fetching dependencies.
- Record durable format changes in the design notes, and what users notice in [CHANGELOG.md](CHANGELOG.md).
