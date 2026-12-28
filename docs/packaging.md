# Native candidate packages

The packaging tools produce local test candidates. They have no production signing credentials, notarization, trusted update feed or release permissions. Each package includes the [AGPL-3.0-only license](../LICENSE). See the [release guide](releasing.md) for GitHub draft assembly and the [release requirements](distribution.ru.md) for the remaining public release checks.

## Build on the target platform

Use the workspace Rust toolchain, the checked-in lockfile, Git and Python 3.11 or newer. Install the native toolchain and [GPUI prerequisites](https://gpui.rs/docs/platforms/linux/) for the target. The [CI workflow](../.github/workflows/ci.yml) contains the runner setup. Use a clean source revision and a fresh output directory.

```sh
python scripts/package.py --check-lock
python scripts/release.py build
python scripts/package.py --output dist/candidate
python scripts/package.py --verify dist/candidate
```

The release build calls Cargo with the locked dependency graph. It remaps local paths in Rust diagnostics and checks the executable for the original home, registry, workspace and target prefixes. Use this command before packaging a build for distribution.

The packaging script selects the host target, resolves Cargo's target directory and checks the executable version. Pass `--binary` for another path to a trusted local build. Packaging executes that binary with `--version`. Build the binary and inventory from the same sources and configuration.

| Native target | Build tools | Outputs |
| --- | --- | --- |
| Windows x64 MSVC | Visual Studio C++ tools, Windows SDK and Inno Setup with `ISCC` available | Per-user installer and portable ZIP |
| macOS arm64 | Xcode, Metal toolchain, `codesign` and `hdiutil` | DMG with an ad hoc signed `Gitik.app` |
| Linux x64 GNU | Ubuntu 24.04 build dependencies and `dpkg-deb` | amd64 DEB and tar.gz |
| Linux arm64 GNU | The same native dependencies on ARM | arm64 DEB and tar.gz |

On Windows, the optional PowerShell 7.2 helper downloads a pinned [Inno Setup](https://jrsoftware.org/inno-setup/downloads) build, checks its SHA-256 and [publisher signature](https://jrsoftware.org/inno-setup/downloads/verify), then extracts the [portable compiler](https://jrsoftware.org/inno-setup/documentation/topic_technotes.htm) under `target/qa`. Run this before packaging to enable it in the current shell. For an existing extraction use `-VerifyOnly`.

```powershell
$compiler = ./scripts/prepare-inno.ps1
$env:PATH = "$compiler;$env:PATH"
```

Windows builders without Inno Setup can run `python scripts/package.py --portable-only --output dist/portable`. Run `python scripts/package.py --inventory-only --output dist/inventory` for the Cargo inventory without an executable. Each command refuses an existing destination. Packaging does not change Git settings, install software, publish a release or register an update service.

## Application icons

The application and setup executable use `packaging/gitik.ico`. The Mac bundle uses `packaging/gitik.icns`. Both come from the Linux icon, `packaging/gitik.svg`. Only when changing the artwork, regenerate them with `tauri icon packaging/gitik.svg -o target/icons` using Tauri CLI 2.13.1. Copy `icon.ico` and `icon.icns` to their Gitik filenames in `packaging/`. Normal builds use the checked-in files.

## Inspect a candidate

Open the packaged README offline. Follow its keyboard and undo links and check both screenshots. The Windows and Linux archives keep these files under `docs/` beside the README. The DEB places the README in `/usr/share/doc/gitik`. On macOS use `Gitik.app/Contents/Resources`. The design, validation, packaging and test references give paths in the source tree.

- `manifest.json` records host, version, source revision and worktree state when available, lockfile digest, original executable digest, tool versions, file sizes and SHA-256. A dirty checkout requires a new build from committed sources for distribution. `--verify` checks that the exact local files match the supplied manifest. Obtain independent proof of the publisher and manifest before trusting a downloaded build. An attacker able to replace both files and manifest can also replace these hashes.
- `--check-lock` requires crates.io checksums for all registry packages. Review any new source before changing the allowlist. Local workspace packages are tracked by the source revision.
- `*.cdx.json` is a CycloneDX 1.6 inventory of the target's reachable Cargo dependencies, including build inputs. `THIRD-PARTY-NOTICES.md` collects declared licenses and notices found at crate roots. Manually review missing or nested notices, bundled native libraries, compiled assets and system dependencies. Run the RustSec audit and resolve or explicitly review every finding before distribution.
- `python -B scripts/check_inventory.py dist/candidate <schema-file>` validates the package against the [CycloneDX 1.6 schema](https://cyclonedx.org/schema/bom-1.6.schema.json) and checks that dependency references resolve. CI uses `jsonschema==4.26.0` and verifies the schema digest before reading it.
- `missing_public_docs` identifies absent source documents. A local candidate remains `publishable: false` even when this list is empty. CI retains short-lived test artifacts and has read-only repository permissions.

## Install and remove in a test environment

Use the matching architecture and a system Git visible from the desktop launcher. End users need no Rust toolchain, SDK, Node, browser or WebView. OS and Git minimum versions remain subject to clean-machine testing. Record the exact tested versions. Use an isolated account and disposable repositories. Launch the installed executable with `--profile DIRECTORY REPOSITORY` to keep a second test profile separate.

**Windows.** Run the installer as the test user and launch Gitik from Start. The default install location is `%LOCALAPPDATA%\Programs\Gitik`. The default profile lives under `%LOCALAPPDATA%\Gitik\data`. Remove the installed program from Installed apps. For a portable test extract the ZIP into a fresh directory, run `Gitik\gitik.exe` and remove that directory after closing the program. The portable executable still uses the normal profile unless overridden.

**macOS.** Mount the DMG on Apple silicon, copy `Gitik.app` to Applications, eject the volume and launch from Finder. The default profile is under `~/Library/Application Support/Gitik`. Move the app to Trash to remove it. Ad hoc signing only supports local testing. If Gatekeeper blocks the package, record the failure and leave system protection enabled.

**Linux.** Install the local DEB with `sudo apt install ./dist/candidate/<package>.deb`, replacing the placeholder with the exact filename. Start Gitik from the application menu or run `gitik`. Test both native X11 and Wayland sessions with graphics drivers that provide Vulkan and the runtime libraries declared by the DEB. The archive alternative uses `gitik/gitik` after extraction and relies on the same system libraries. The default profile is under `$XDG_DATA_HOME/gitik` or `~/.local/share/gitik`. Remove the package with `sudo apt remove gitik` or remove the extracted test directory.

Uninstalling a package should leave the profile, repositories and Git configuration intact. Check that behavior explicitly on each system.

For a trusted, locally generated Windows package, `python -B scripts/install_windows.py dist/candidate` exercises the installer twice with the private `/GITIKQA=1` option. It uses a different application ID and a fresh folder under `target/qa`, skips the Start menu shortcut and [uninstall registry entry](https://jrsoftware.org/inno-setup/documentation/topic_setup_createuninstallregkey.htm), then invokes only the uninstaller created there. Check the normal installer separately on a disposable clean system, including shortcuts, registration and launch from Start.

## Update and rollback rehearsal

1. Verify a previous known-good artifact independently and record its hash. On a first release use a separate test build and label the rehearsal accordingly.
2. Finish all Git operations, close Gitik and back up the entire isolated profile including drafts and reviews. Keep a copy of the prior installer and record its matching profile revision.
3. Verify the candidate, install it normally and reopen the profile. Test migration and repeat installation. Reject unexpected versions, architectures, changed hashes and unidentified publishers.
4. On failure close the candidate and preserve its profile separately. Restore the previous verified package and use the matching backup profile. Changes after the backup may be absent. Leave Git repositories, keys, Git settings and update trust data untouched.

For a public release, finalize signing and packaging before generating the trusted manifest. Prepare the corresponding source archive, SBOM, notices, provenance, English release notes and independent verification instructions. Recheck the [acceptance report](testing.md) for the exact files after every change. The owner approves a specific channel and publishes manually.
