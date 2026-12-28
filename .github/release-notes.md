## Gitik 0.1.0

The first release of Gitik, a native desktop client for exploring Git history, reviewing changes and building commits. Gitik uses the Git installation on your machine. You can work locally without signing in.

### Try it

- Follow the dotted line from **WIP** to the commit you are working on. Search by author, path, date or revision while keeping the surrounding history in view.
- Stage a file, hunk or individual line. Review moved files, compare branches and return to a saved review after switching repositories.
- Compare images side by side, slide a divider, blend revisions or highlight changed pixels. Press **Shift+Z** to jump to the area that changed.
- Hold **Ctrl** or **⌘** to see shortcuts beside the controls. Press **?** to search the keyboard reference.

### Install

Install Git first. Choose the package for your system.

| System | File |
| --- | --- |
| Windows x64 | `gitik-0.1.0-windows-x64-setup.exe` or portable `gitik-0.1.0-windows-x64.zip` |
| macOS on Apple silicon | `gitik-0.1.0-macos-arm64.dmg` |
| Linux x64 | `gitik-0.1.0-linux-x64.deb` or `gitik-0.1.0-linux-x64.tar.gz` |
| Linux arm64 | `gitik-0.1.0-linux-arm64.deb` or `gitik-0.1.0-linux-arm64.tar.gz` |

Windows builds are unsigned. The macOS app has an ad hoc signature and is not notarized. Linux packages are built on Ubuntu 24.04 and require a working graphics driver. Updates are manual. Start with a disposable checkout and review the paths before trusting a repository.

### Verify and inspect

Compare the SHA-256 of your download with `SHA256SUMS`. The release includes the source archive `gitik-0.1.0-source.zip`, a build manifest, per-platform CycloneDX inventories and third-party notices. Gitik is licensed under AGPL-3.0-only.
