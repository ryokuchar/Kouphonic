# Publishing Kouphonic

## Public repository and release files

The repository contains the application and local patched crates, the Cargo manifests and locks, build and UI assets, licenses and source notices, development scripts, test harnesses, redistributable fixtures, documentation and the README previews under `docs/screenshots/`.
The public repository root is listed in [`.gitignore`](../.gitignore); review the individual staged paths against the final source manifest before the first commit.
Keep the complete Cargo registry export and the separately frozen adapter input in the corresponding-source archive.
Retain original dependency metadata, source-level notices, modification records and the release's native build configuration and input manifests.
See the [recipient rebuild guide](RECIPIENT_REBUILD.md) for the source layout and commands.
See [native source and configuration](NATIVE_SOURCE_PROVENANCE.md) for the DLL set selected by the 1.0.0 source.

| GitHub Release file | Contents |
| --- | --- |
| `Kouphonic-<release>-windows-x64.zip` | `Kouphonic.exe`, the four exact DLLs under `native/ffmpeg/`, `LICENSE`, the notice bundle, `RELEASE-BUILD.json` and instructions with the corresponding-source download location |
| `Kouphonic-<release>-corresponding-source.zip` | The release source tree, preferred FFmpeg/Opus source, adapter build snapshot, locked registry source, build instructions, source and build manifests, and native correspondence records |
| `SHA256SUMS.txt` | SHA-256 hashes of both ZIP files |

Keep generated application state, private build receipts, test output, local caches, developer tools, SDK files, system fonts and personal media outside the published payloads.
Check for portable installation state inside source subdirectories, including `library.db` and its SQLite companions, settings, queue and playlist journals, and cached files.
Keep workspace-specific build receipts under `local-private/` and add only reviewed, path-free records to the public correspondence allowlist.
Keep the release ZIP and the corresponding-source archive available together under the release tag so recipients can download both without authentication or a further charge.
Record the Windows edition, architecture and OS build for the build and test environments in the release notes.
State the scope of any playback tests on physical audio devices.
Tell recipients to extract the full ZIP into a writable folder, launch `Kouphonic.exe` and expect settings and library data in `data/` beside the executable.
State whether the EXE has an Authenticode signature and record which startup and playback checks ran.
Link to rebuild and verification instructions at the release commit so the guide stays paired with the downloads.
Use a new release identifier for revisions after a release is finalized so its published checksums continue to identify the original assets.

## Source and build manifests

Build from the reviewed commit and set `source_commit` in `RELEASE-BUILD.json` to its full SHA.
Generate `PUBLIC-SOURCE-MANIFEST.json` from the same Git tree and place its exact SHA-256 in `source_root_manifest_sha256`.
Include byte-identical `RELEASE-BUILD.json` in the Windows and corresponding-source ZIPs.
Include both files in `SOURCE-EXPORT.json` and verify their archive entries alongside the rest of the corresponding-source payload.
The public source manifest covers the publisher's project tree, while the export manifest covers the delivered source bundle with its extra inputs and vendor configuration.
Run [download verification](RECIPIENT_REBUILD.md#verify-the-downloads) against the final ZIPs and the commit intended for the release tag.
Run the [recipient notice audit](RECIPIENT_REBUILD.md#audit-the-distributed-notices) and the [offline application rebuild](RECIPIENT_REBUILD.md#rebuild-the-application-with-the-supplied-dlls) from a fresh corresponding-source extraction.

## Commit identity and source review

Copy the account's GitHub-provided `noreply` address from GitHub Settings → Emails after choosing the public author name.
After initializing Git, set the identity in the repository's local config.

```powershell
git config --local user.name '<public author name>'
git config --local user.email '<GitHub-provided noreply address>'
git config --local user.useConfigOnly true
git var GIT_AUTHOR_IDENT
git var GIT_COMMITTER_IDENT
git status --short --untracked-files=all
```

Confirm that both identities show the intended public name and address, including when a shell overrides the Git identity through environment variables.
After `git add .`, compare `git ls-files --stage` with the reviewed source inventory and inspect staged content with `git diff --cached` before creating the first commit.
Review new credentials, personal paths, reparse points, large objects and any binaries that appear in the staged files.
Retain upstream copyright names and upstream package identities.
Keep credentials out of the remote URL and review the commit author and committer again before publication.

## Build with the public repository link

Set the build environment's `KOUPHONIC_PUBLIC_REPOSITORY_URL` only when the intended public GitHub repository address is approved for embedding in Settings → About.
The default build omits that button, and an address must be an HTTPS GitHub repository URL without credentials, query parameters or a fragment.
The URL may end in `.git` and is embedded as supplied when it passes validation.
Kouphonic validates the effective value in its build script after Cargo applies its configuration and emits an application input containing only the accepted URL, if any.
Token-shaped repository names are rejected, and an accepted URL is still checked for credentials.
Use the same approved environment value when scanning the final ZIP's executable and DLLs.
Check that the actual executable contains the approved URL and that its About view shows the GitHub button.
Review account identifiers in the release description and portable README against the approved public release address.

## Binary and license review

Use the [notice inventory](../assets/licenses/README.md) and [distribution supplement](../assets/licenses/distribution/README.md) to assemble readable third-party texts alongside the executable.
Run `python -B dev/scripts/export-release-notices.py --output local-private/build/release-notices` from the repository root, then put the exported directory in the runtime ZIP as `licenses/`.
Check the final application toolchain against the supplied Rust library notice version and collect the matching text if the toolchain changes.
Record the exact Microsoft toolset, SDK and selected static libraries, then review the corresponding terms and inspect all final PE imports, delay imports and dynamic loading.
Keep the Windows system dependencies and any explicitly licensed redistributable payload identified in the release record.
See the [Microsoft redistribution terms and deployment guidance](LICENSE_AND_DISTRIBUTION.md#distribution-requirements).

Scan archive entries, documentation, embedded media and image metadata, ASCII and UTF-16 strings, and PE CodeView/PDB references in the actual EXE and DLLs for credentials, account identifiers and machine-specific paths.
Use the [public build scripts](DEVELOPMENT.md#public-build-profiles) for the application executable and keep linker PDBs, Cargo artifacts, compiler logs and full build receipts private.
Run `python -B dev/scripts/public_build.py scan <application-exe> <runtime-dlls>` on the five images extracted from the actual release ZIP.
The check reports credential patterns, local identities, unreviewed email addresses and UNC share paths without disclosing their values.
It retains contact addresses from the pinned notice texts and the upstream FFmpeg mailing-list address, and records image hashes and the presence of Authenticode metadata.
Review the certificate subject before distributing a signed build.
Check the FFmpeg configuration strings and compiler-expanded source locations for absolute paths even when the public build records contain only relative paths.
Review findings before packaging and repeat the scan on the files actually extracted from the final ZIP.
Bind the final verification results to the release commit and both ZIP hashes.

GitHub account and source-delivery references are available in [GitHub's commit-email guide](https://docs.github.com/en/account-and-profile/how-tos/email-preferences/setting-your-commit-email-address) and [GPLv3 sections 1 and 6](https://opensource.org/license/gpl-3-0).
