# Contributing to Vetvi

Vetvi is distributed under the [GNU Affero General Public License, version 3 only](LICENSE). This guide covers local development and review.

## Report a problem

Use the [bug report template](.github/ISSUE_TEMPLATE/bug_report.md) for public issues. For an unexpected write, include any relevant entries from [Diagnostics](docs/diagnostics.md) after reviewing them. Describe what you did and what remained in Git. If the action could lose data, avoid repeating it on a real checkout. Follow [SECURITY.md](SECURITY.md) for vulnerabilities.

## Set up a development machine

Install Git on `PATH` and Rust through rustup. The workspace pins Rust 1.100.0 with rustfmt and Clippy in `rust-toolchain.toml`. Use Python 3.13 for the test tools, matching CI. Substitute `python3` for `python` where needed.

| Target | Native tools and libraries |
| --- | --- |
| Windows x64 | Visual Studio C++ Build Tools with MSVC and the Windows SDK, Git for Windows. Installer checks also need Inno Setup. |
| macOS arm64 | Xcode with the macOS SDK and Metal tools. Check `xcrun --sdk macosx metal --version` and `xcrun --sdk macosx --find metallib`. |
| Linux x64 and arm64 | C/C++ build tools, Clang, pkg-config, development packages for Fontconfig, OpenSSL, Wayland, X11, XCB and xkbcommon, plus a Vulkan driver. See the Ubuntu package list in `.github/workflows/ci.yml`. Test X11 and Wayland separately. |

## Build and test

Run from the workspace root. Use `cargo fmt --all` to format edited Rust files before checking the result.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p vetvi-app
python scripts/test_tooling.py -v
python scripts/test_release.py -v
python scripts/release.py check
python scripts/acceptance.py registry
```

Start a disposable checkout with a separate application profile.

```sh
python scripts/fixtures.py demo
cargo run --release --locked -p vetvi-app -- --profile target/dev-profile target/fixtures/demo
```

The generator writes repositories and JSON manifests under `target/fixtures`. For a fresh run, pass `--output target/another-run` and adjust the checkout path. Try `wide` for merge-heavy history, `review` for comparisons and `edge` for unusual Git states. Use disposable local remotes for write tests.

For optional history benchmarks, generate both large presets in the default directory. The million-commit preset also creates a copy without a commit-graph.

```sh
python scripts/fixtures.py regular
python scripts/fixtures.py million
cargo test --release --locked -p vetvi-git --test read read_latency -- --ignored --nocapture
```

These timings cover Git reads only. Measure input to visible frame separately for UI changes.

For release packaging, validation and GitHub drafts see the [release guide](docs/releasing.md).

## Prepare a change for review

For a new command or UI component, follow the [interface guide](docs/interface.md) and [keyboard conventions](docs/shortcuts.md).

Use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) with a short imperative subject, for example `fix(graph): preserve the selected commit on refresh`.

1. Describe the problem with the source revision, OS, architecture, Git version, fixture, exact steps, expected result and observed result. For a security issue, follow [SECURITY.md](SECURITY.md).
2. Keep the change focused. Add a regression test. For Git operations, check repository state before and after success, refusal and cancellation.
3. Keep UI text in English and preserve user text. Include before and after screenshots from the same fixture, theme, scale and window size. Exercise keyboard-only navigation, focus restoration, a second keyboard layout and text composition. Check graph edges at page boundaries.
4. Give the reviewer the reproduction steps, tests run and remaining platform gaps. Reviewers should reproduce the original failure, verify the fix and check for data loss or unintended network activity. Release approval stays with the owner.
