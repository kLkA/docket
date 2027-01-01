# Contributing

Open an issue before a large change. A small correction can come as a pull request at once.

## Before a pull request

You need Rust 1.86 or newer with `rustfmt` and `clippy`, a C compiler for the crate `ring`, and Python 3.9 or newer.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked -- --include-ignored
python3 tests/install.py
cargo build --locked && python3 tests/documents.py
shellcheck install.sh examples/tour/*.sh
```

- Write the test first, and see it fail.
- The tests of a module use its fake server, the one of the feature `fake`. They never call a real tracker. A new call needs its answer in the
  fake, as the documentation of the tracker describes it.
- [examples/tour](examples/tour/README.md) is a script that runs nearly every command. Use it to try a change on a server for tests.
- The core and the base know no service, also not in a comment.
- A new ability of the core needs a test in `docket_core::testing::contract`, so every module has to pass it.
- The tests of the completion ask bash, zsh and fish, and skip a shell that is not installed. `REQUIRE_SHELLS=1` makes that a
  failure, as in CI.
- The examples in the documents are real output. `tests/documents.py` runs them and names each difference. It also checks the links, the
  version, the commands and the Rust code in the documents.
- The version stands in `Cargo.toml`, once for all crates. `tests/documents.py` names the other files that must follow. The plugin of the AI
  agents is updated only when the version changes.
- After a change of the dependencies run `cargo fetch --locked` and `python3 tests/licenses.py --write`.
- Add a line to [CHANGELOG.md](CHANGELOG.md) when a user can see the change.
- A part that is not special for trackers belongs to `docket-base`.
- The pictures in `docs` are drawn by hand. Change `docs/architecture.svg` together with `docs/design.md`, and `docs/change.svg` when the output
  of `plan` or `apply` changes.
- Do not put a real token, name, issue or address into a test. Use invented data.

## Add an action

A new write is one `plan_...` function of the client, one case in `prepare` with the values that it depends on, one function in a trait of
`crates/docket-core/src/service.rs` and in each module that has it, and one command in `crates/docket`. The reasons are in
[docs/design.md](docs/design.md). For another tracker see [docs/new-module.md](docs/new-module.md).

Your contribution is under the MIT license of this project.
