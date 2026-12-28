# Distributing Vetvi 1.0

English · [Russian](distribution.ru.md)

This specification describes the release target. The [current packaging guide](packaging.md) and [release procedure](releasing.md) describe the available tooling. Development, local builds, tests and rehearsals work without publishing rights, production keys or certificates. The project uses [AGPL-3.0-only](../LICENSE).

## DIST-01. What the user installs

Provide a native package and installation guide for every supported environment. Alternative formats must meet the same acceptance criteria.

| Platform | Suggested package | Document and test |
| --- | --- | --- |
| Windows x64 | EXE installer | Installation scope, Start menu, profile location and uninstall |
| macOS arm64 | DMG containing the app | Copy to Applications, first launch from Finder, system requirements and publisher verification |
| Linux x64 | Distribution package and portable archive | Libraries, graphics driver, desktop and terminal launches on X11 and Wayland |
| Linux arm64 | Equivalent arm64 packages | Confirm dependencies, X11 and Wayland independently on arm64 |

Require system Git. Users can run the app without Rust, SDKs, Node.js, a browser or a WebView. Verify the discovered Git version and capabilities from graphical launches too. Explain missing or unsuitable Git, identify the path when known and offer Choose Git executable and Retry. Leave user Git configuration intact during installation.

Document minimum verified OS, Git and library versions per package. Base these claims on real test environments. About should identify app version, build, platform and Git version. Keep all app-controlled interface and installer text in US English.

## DIST-02. Source distribution

Include primary English documentation at the same revision as the source. Check links, run commands from a clean clone and match screenshots to the candidate.

| File | Required information |
| --- | --- |
| [README](../README.md) | Purpose, systems, installation, download checks, first launch, shortcuts, network use, limits, build and support links |
| [Security policy](../SECURITY.md) | [Supported versions and a verified private reporting channel](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/add-security-policy), safe report content and how to get fixes. Avoid promising an unavailable channel. |
| [Contributing](../CONTRIBUTING.md) | Developer dependencies by OS, build, formatting, tests, fixtures, UI checks, reproduction steps and review process |
| [Changelog](../CHANGELOG.md) | User-facing changes, incompatibilities, profile migrations, fixes, limits and rollback to a supported version |

Include LICENSE with every package and match its metadata. Derive THIRD-PARTY-NOTICES.md from shipped components including fonts, icons and native libraries. Maintain English instructions for building, verifying, updating and withdrawing releases.

## DIST-03. Builds and dependencies

Use one revision, application version and Cargo.lock across platforms. Record compiler, options, target architecture, features, SDK and packaging tools and OS dependency sources. Use [Cargo with --locked](https://doc.rust-lang.org/cargo/commands/cargo-build.html). Check tracked files for build-time changes.

- Add documentation and package completeness to [QA-06](quality.md). External changes run without publishing rights or release keys. Use [minimal permissions and full commit pins](https://docs.github.com/en/actions/reference/security/secure-use) for third-party actions.
- Review dependency changes, unknown sources, yanked versions and [RustSec advisories](https://rustsec.org/). Audit on dependency changes, regularly and before release. Record date and data source. Exceptions need applicability, owner and review date. Leave an unavailable database check open.
- Generate a machine-readable [CycloneDX](https://cyclonedx.org/specification/overview/) or SPDX inventory for each package. Check versions, provenance, dependencies and identifiers against the real contents. Separate embedded components from runtime prerequisites and build tools. Validate schema and association with the final package.

## DIST-04. Verifiable release files

Use `vetvi-<version>-<os>-<arch>.<format>` names. Include source, packages, inventories, notices, build provenance, checksums and independent verification instructions. Remove personal paths, private repository data and credentials from reports.

Complete signing and packaging before computing checksums. The manifest should identify version, channel, revision, exact filenames, platforms, sizes and SHA-256 values. Associate each package with its inventory and provenance. Verify manifest authenticity against a trusted publisher. Explain first-download trust independently of the downloaded archive.

Record actual publisher verification for each file. With [Windows signing](https://learn.microsoft.com/en-us/windows/win32/seccrypto/using-signtool-to-verify-a-file-signature), verify signer and installer. Record macOS signature and notarization status and launch the downloaded package under normal [Gatekeeper](https://support.apple.com/guide/security/gatekeeper-and-runtime-protection-sec5599b66df/web) settings. Keep OS protection enabled. For [GitHub attestations](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations), check the expected repository, workflow and commit.

Identify unsigned local candidates explicitly. Use them to test behavior and packaging. The public channel requires verifiable final files with [QA-08 and QA-09](quality.md) evidence.

## DIST-05. Update and recovery

The initial version uses manual installation. The [update proposal](updates.md) requires explicit checks. Startup, idle time and repository opening should cause no update traffic. A requested check sends no project names, paths, refs or persistent user ID. Display current and offered versions, channel, size and release notes. Exclude prereleases from stable. Refer package manager installations to their own update mechanism.

For built-in downloads, use a maintained signed-metadata library such as an implementation of [The Update Framework](https://theupdateframework.io/docs/overview/). Validate publisher, freshness, channel, platform, version, size and hash. Preserve the running installation after tampering, expired metadata, downgrade offers or interruptions. Allow canceling checks. Require explicit download and installation.

Wait for Git operations and saved state before installing. Back up compatible settings, drafts and reviews before migration. If migration or first launch fails, support restoring the last working installation with its profile. Explain newer data at risk. Leave repositories, keys, updater trust history and Git settings untouched.

Provide separate manual rollback steps with previous-build provenance and profile compatibility checks. Rehearse success, authenticity failure, low disk space and migration failure with test artifacts and isolated profiles. Mark first-release rehearsals separately from actual upgrades across released versions.

## DIST-06. Owner approval and publication

1. Prepare a local candidate set, evidence and outstanding public release requirements. Continue independent development and verification if credentials are unavailable.
2. The owner approves channel, version, provenance and verification. Match revision, tag, metadata, documentation, notes and exact tested hashes. Repeat affected checks after any repackaging.
3. Once authorized, prepare a [GitHub release draft](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository) containing all assets. Verify completeness. The owner publishes manually. A tag and successful CI alone never publish.
4. After publication, compare downloads with the verified manifest. Only then update channels or external catalogs at the owner's direction. For defects, suspend distribution, identify affected versions and document recovery. Ship the correction under a new version and preserve the decision record.
