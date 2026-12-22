# Contributing

Issues are open to everyone, in English or Ukrainian. For a wrong number, attach
the report (it contains no user name, computer name or paths) and say what Task
Manager showed at the same time.

Before a pull request:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo deny check
```

All of it works on Linux and macOS too, except for the Windows part (`src/win`),
which CI builds and tests. To check it from Linux, install MinGW-w64 and run
`rustup target add x86_64-pc-windows-gnu`, then
`cargo clippy --all-targets --target x86_64-pc-windows-gnu`.
`cargo run --example demo_report -- demo.html` writes a report with generated data.

Ground rules:

- **Neutral.** Every program is measured in the same way. No special cases for any product.
- **Read-only.** Only system counters. No injection, no hooks, no handles to other processes.
- **Honest.** What was not measured is shown as "—", never as zero.
- **Light.** At most about 1 % CPU; CI fails above that.
- **Few dependencies**, under MIT, Apache-2.0 or BSD only (`cargo deny` checks).
- No secrets, internal addresses, personal paths or real people's recordings in code, tests and examples.

Contributions are accepted under the project's licenses, MIT OR Apache-2.0.
