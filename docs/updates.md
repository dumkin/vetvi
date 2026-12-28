# Native updates for Vetvi

English · [Russian](updates.ru.md)

This is an engineering proposal. Vetvi 0.1.0 uses manual updates. The current release adds no updater, background checks, update server or signing keys.

## Recommendation

Consider optional checks and downloads first for an official Windows installation. Ask before installing and restarting. Portable builds can offer a notification and release link. A package manager should handle DEB upgrades. Evaluate Sparkle separately once a signed macOS build is available. Share the interface and scheduling where practical and identify the installation method at packaging time.

Decide who maintains trusted metadata and signs releases before enabling automatic installation. Until regular renewal and verification are sustainable, link directly to [GitHub Releases](https://github.com/dumkin/vetvi/releases). Exclude unsigned local builds from the channel.

## Lessons from k10s

These observations come from a local source review of k10s commit `6f7418e` on `release/v0.3.0-rc1`. A live publication was outside the review.

- `crates/k10s-app/src/updates.rs` checks the embedded address and public key, retains check results, downloads the package and verifies that the selected release still matches before installation. Check and download timeouts are 30 seconds and 15 minutes.
- `ui/src/state/updates.ts` delays the first check by 15 seconds, repeats every six hours and stores negative results by installed version. It supports manual checks, automatic downloads, one notice per version and restart confirmation. A scheduled error leaves the app usable.
- `.github/workflows/release.yml` uses a GitHub draft, signed packages and validation of `latest.json` through `scripts/update-feed.mjs`. A draft attachment alone establishes no update readiness.
- k10s uses a Tauri installer plugin. Vetvi owns its profile and native packaging. Coordinate running Git operations, unsaved drafts, multiple worktrees and independent profile processes.

## Proposed workflow

1. Embed product ID, channel, package type and trusted root in official builds. Bind the artifact to OS, architecture and format. Exclude developer and third-party packages from self-update. Keep server selection independent of repository configuration. Stable excludes prereleases. Require explicit selection of the RC channel.
2. Add a manual check, last success time and manual, notify or background-download modes to Settings → Updates. Start with manual checks. After opt-in, check 15 seconds after the workspace opens, then about every six hours with jitter. Store checked version, channel and time. Bypass cache on manual checks and recheck after clock rollback. Limit concurrent checks to one.
3. Show version, size, date and release notes. Request metadata and the package without repository lists, remote addresses or profile identifiers. Bound time, size, HTTPS hosts and redirects. Stream into a private temporary file. Verify signed metadata, length and digest, then verify again immediately before installation. If a newer release appears, invalidate stale requests and keep versions separate.
4. Expose Restart and update in commands and status. Check every process using this installation. Defer while cloning, applying a patch, writing the index, rebasing or editing unconfirmed data. Explain the reason. Save drafts, patch positions and tab order. Finish background reads, flush the profile and release its lock. Never stash, switch or abort for the user.
5. A separate installer waits for exit and installs the chosen version. On startup, validate the profile, open a window and record success. On failure offer retry, the prior verified package or the log. Before a schema change, back up SQLite consistently, including WAL data. Restore a compatible profile after an incompatible migration. Keep working trees out of application rollback.

## Delivery and trust

Evaluate [TUF](https://theupdateframework.io/docs/metadata/) with the [tough Rust client](https://docs.rs/tough/latest/tough/). Serve versioned files through GitHub Releases and signed metadata from a separate static project HTTPS endpoint. Embed the root and rotate it under TUF rules. Persist trusted metadata versions independently. Enforce expiry and freshness. Begin with four primary roles without delegation. Keep root keys out of regular CI. Plan rotation, scheduled timestamp renewal and failure alerts. Budget for metadata maintenance between releases.

A neighboring SHA-256 file can be replaced alongside an archive. Use independent trust for automated installation. Prepare a draft, sign binaries, package, record final lengths and digests, test the upgrade and verify every target. After publication, test the actual download URLs before advertising the release through metadata. Withdraw defective targets and issue corrections with a new version.

| Delivery | Installation | Verification |
| --- | --- | --- |
| Windows x64 Setup | Retain the Vetvi AppId and per-user target in [windows.iss](../packaging/windows.iss). Hand off to verified Setup after consent without forcing processes to exit. | Verify trusted signer for EXE and Setup, paths, ordinary privileges, a second profile and locked files. See [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) and [Inno Setup](https://jrsoftware.org/inno-setup/documentation/topic_setup_closeapplications.htm). |
| Windows ZIP and Linux tar.gz | Offer the release, download a verified archive on request and reveal its folder. Preserve arbitrary user folders. | Test read-only storage, low space and launch from a temporary folder. |
| Linux DEB | Use signed APT distribution when available. Until then, link to the package and respect the installation method. | Never request sudo from Vetvi. Check the upgrade under [apt-secure](https://manpages.debian.org/trixie/apt/apt-secure.8.en.html). |
| macOS | Evaluate [Sparkle](https://sparkle-project.org/documentation/) and a separate appcast for signed, notarized builds. Keep one scheduler. | Check launches from DMG, App Translocation and updates in Applications. Test Apple silicon and any future Intel target separately. |

## Checks before enabling updates

- Upgrade, reinstall, offline use, proxy, 404, corruption, write failure and termination between download and install.
- Wrong signature, expired metadata, wrong architecture or channel, downgrade, key rotation and file replacement after verification. Invalid inputs must prevent installer launch.
- Thirty tabs, two linked worktrees, uncommitted edits, conflict and a concurrent index writer. Compare HEAD, index and files for changes attributable to Vetvi.
- Failed first launch, profile restore and return to a working package without a restart loop. Check local builds for unexpected update traffic.

Start with two test-signed Windows builds in an isolated VM, a private test channel and a reproducible rollback. Measure success by the actual running version and preservation of the working session.
