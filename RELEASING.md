# Cutting a release

GitHub Releases are created by [`.github/workflows/release.yml`](.github/workflows/release.yml) when a version tag is pushed. This document does not publish a release. Do not tag until the maintainer has reviewed the commit that should ship.

The workflow does not publish to crates.io. Crate publication is a separate step and is not automated.

## What the workflow builds

A tag matching `v*.*.*` (for example `v0.4.0`) runs `cargo build --release --locked` and attaches these archives plus `SHA256SUMS`:

| Archive | Platform |
| --- | --- |
| `ironmem-x86_64-unknown-linux-gnu.tar.gz` | Linux x86_64 (glibc) |
| `ironmem-x86_64-apple-darwin.tar.gz` | macOS Intel |
| `ironmem-aarch64-apple-darwin.tar.gz` | macOS Apple silicon |
| `ironmem-x86_64-pc-windows-msvc.zip` | Windows x86_64 |

Each archive contains the `ironmem` binary (`ironmem.exe` on Windows), README and LICENSE. The default feature set is used, so the binaries do not include the optional `local-onnx` or `gpu` features. Linux aarch64 is not built.

The release job refuses to publish if any of those four archives is missing. `SHA256SUMS` is generated from the staged files on the release runner.

## Sign a candidate for review

After CI passes on the merged commit, dispatch the Release workflow on
`main` with `sign_candidate` enabled. The job signs the four default
archives through a candidate manifest. It checks the signature before
uploading the artifact and has read-only repository access. A manual run
cannot publish a release. Never install a candidate as a tagged release.

```sh
gh workflow run release.yml --repo BMC-INC/Iron-mem --ref main -f sign_candidate=true
```

Confirm that the workflow ran on the commit under review. Download its
`signed-candidate-<commit>` artifact into an empty directory. In a clean
checkout at the reviewed commit, set `dir` to that directory and `tag` to
the expected version including the v prefix. Use the same tools as below.

```sh
cosign verify-blob --bundle "$dir/CANDIDATE.json.sigstore.json" \
  --certificate-identity "https://github.com/BMC-INC/Iron-mem/.github/workflows/release.yml@refs/heads/main" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com "$dir/CANDIDATE.json" &&
python3 scripts/release_manifest.py check "$tag" "$dir" "$dir/CANDIDATE.json" --candidate
```

A tag push rebuilds the archives. Verify the new bytes against the tag
identity and its own signed manifest before upgrading.

## How to cut a release

1. Set `version` in `Cargo.toml` and `Cargo.lock` to the version you are shipping, and add `docs/releases/vX.Y.Z.md`. The workflow verifies that the tag matches the package version. CI on `main` should already be green (`cargo test` and `cargo clippy --all-targets -- -D warnings`).
2. Merge the changes that belong in the release.
3. Tag that commit and push the tag:

```bash
git checkout main
git pull
git tag vX.Y.Z
git push origin vX.Y.Z
```

4. Watch the Release workflow. On success it opens a GitHub Release for that tag and uploads the archives and `SHA256SUMS`.
5. Check that all four archives and the checksum file are on the release before announcing it.

If a published build is wrong, do not move the existing tag. Fix `main`, bump the version, and tag the new commit.

## Install from a release binary

Download the archive for the machine, check it against `SHA256SUMS`, and put `ironmem` or `ironmem.exe` on `PATH`. The source installers (`install.sh`, `install.ps1`) still build from a git checkout and print how to add `~/.ironmem/bin` to `PATH`. macOS and Windows may warn about an unsigned binary the first time it runs.

## Verify a signed release

Download `RELEASE.json`, `RELEASE.json.sigstore.json`, the four archives, and
`SHA256SUMS` from the same GitHub Release into a clean directory. The signed
manifest identifies the version, Git commit and tree, and SHA-256 digest of
every platform archive and the checksum list. It authenticates the project’s
endorsement of those exact bytes. Existing release signatures are retrospective.

Use [Cosign](https://docs.sigstore.dev/cosign/system_config/installation/) 3.1.5
or compatible. The signature bundle supplies the ephemeral public key in its
certificate. Cosign obtains the trusted Sigstore root through its authenticated
TUF repository and verifies the certificate, signature, and transparency-log
evidence. The private key exists only on the ephemeral signing runner. No
private key is stored in the repository or on the public release page.

From a trusted IronMem checkout, set `tag` to the expected version and `dir`
to the download directory, then run:

```bash
case "$tag" in
  v0.4.1|v0.4.2) workflow='sign-existing-release.yml@refs/heads/main' ;;
  *) workflow="release.yml@refs/tags/$tag" ;;
esac
cosign verify-blob --bundle "$dir/RELEASE.json.sigstore.json" \
  --certificate-identity "https://github.com/BMC-INC/Iron-mem/.github/workflows/$workflow" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com "$dir/RELEASE.json" &&
python3 scripts/release_manifest.py check "$tag" "$dir" "$dir/RELEASE.json"
```

The checker needs Python 3.11 or newer and a checkout containing the requested
tag. Use the binaries or check out the authenticated commit only after both
commands succeed. A missing signature, verification error, changed file, or
different local tag means the release has not been verified.
