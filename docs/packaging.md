# Packaging and releases

Mariner ships as one server with two distribution paths. The Docker image
bundles ffmpeg. The single binary requires ffmpeg on the host.

User-facing install guides live in
[mariner-docs](https://github.com/mariner-hq/mariner-docs): Docker, single
binary, configuration, and remote access. This page covers how the artifacts
are built, verified, and released.

## Distribution model

| Artifact | Producer | Registry |
|---|---|---|
| Application image | This repository's `publish.yml` | `ghcr.io/mariner-hq/mariner-app` |
| ffmpeg and ffprobe image | [`mariner-ffmpeg`](https://github.com/mariner-hq/mariner-ffmpeg) | `ghcr.io/mariner-hq/mariner-ffmpeg` |
| Single-binary tarballs | `scripts/release.sh` | GitHub release assets |

The application repository builds and publishes artifacts. Deployment belongs
to a separate consumer repository that pins an image tag or digest, supplies
the `MARINER_*` environment, and owns the deploy webhook. This keeps deploy
secrets out of the source repository and makes upgrades deliberate.

When the ffmpeg artifact is republished, rebuild the application image with a
fresh pull. The ffmpeg tag is mutable, and a cached manifest can otherwise
shadow the new digest. For reproducible deployments, pin the application image
by digest.

## Docker image

The runtime image contains:

- The `mariner` binary, with SQLite linked in.
- The built web client, served at `/`.
- Dynamically linked `ffmpeg` and `ffprobe` from the `mariner-ffmpeg` image
  (including libzimg2 for HDR `zscale` tone mapping).
- VAAPI, QSV, and Intel oneVPL runtime libraries. NVIDIA uses the host
  driver.
- `ca-certificates`.
- A non-root `mariner` user at uid 1000.
- A health check against `/api/v1/health`.

The published image is a multi-arch manifest list (`linux/amd64` and
`linux/arm64`). See [Multi-arch](#multi-arch).

## Single binary

`scripts/release.sh` produces tarballs named
`mariner-v<VERSION>-<LABEL>.tar.gz`, where `<LABEL>` is the Rust target with
the vendor component dropped (`x86_64-unknown-linux-gnu` packages as
`mariner-v<VERSION>-x86_64-linux-gnu.tar.gz`). Each tarball contains the
binary, `web/dist/`, `openapi/spec.json`, a README, both license files, and
the `NOTICE` with the third-party provider attribution.

Targets:

| Target | Type |
|---|---|
| `x86_64-unknown-linux-musl` | Static, primary |
| `aarch64-unknown-linux-musl` | Static |
| `x86_64-unknown-linux-gnu` | Dynamic, host |
| `x86_64-apple-darwin` | macOS |
| `aarch64-apple-darwin` | Apple Silicon |

The musl builds are static on the Rust side, including SQLite. They still need
ffmpeg and ffprobe on `PATH`.

## Release integrity

Every publish produces the metadata needed to verify what was shipped.

### SBOM

`scripts/sbom.sh` generates CycloneDX JSON with `cargo-cyclonedx` pinned to
0.5.10:

| File in `dist/sbom/` | Contents |
|---|---|
| `mariner-<ver>.cdx.json` | The shipped binary's full dependency closure |
| `mariner-<ver>-workspace.tar.gz` | One SBOM per workspace member |
| `SHA256SUMS.txt` | Checksums of both files |
| `version.txt` | The version the files were generated for |

`SOURCE_DATE_EPOCH` defaults to the HEAD commit time, so regenerating the
primary SBOM from the same commit is byte-identical. The workspace tarball
records file mtimes, so only its contents are stable.

On `vX.Y.Z` tags, the SBOM files and their signature bundles are attached to
the GitHub release. `main` builds keep them as workflow artifacts for 90 days.

### Container scan

After the image push, trivy scans the pushed digest and fails the publish on
critical or high findings that have an upstream fix. `--ignore-unfixed` is
deliberate: an advisory the base image cannot patch yet is not something a
Mariner commit can fix.

Accepted findings belong in `.trivyignore.yaml`, one vulnerability id at a
time, with a statement and an expiry date. The entry stops applying on that
date and the finding gates again. Never widen the severity filter or drop
`--ignore-unfixed` to make a build green.

### Signatures

Images and release files are signed with cosign keyless signing. No long-lived
signing key exists. Cosign mints a short-lived Fulcio certificate from the
workflow's GitHub OIDC token and records the signature in Rekor.

Verify an image:

```bash
DIGEST=sha256:<digest from the publish run>

cosign verify "ghcr.io/mariner-hq/mariner-app@${DIGEST}" \
  --certificate-identity-regexp '^https://github\.com/mariner-hq/mariner/\.github/workflows/publish\.yml@refs/(heads/main|tags/v.*)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

cosign verify-attestation --type cyclonedx "ghcr.io/mariner-hq/mariner-app@${DIGEST}" \
  --certificate-identity-regexp '^https://github\.com/mariner-hq/mariner/\.github/workflows/publish\.yml@refs/(heads/main|tags/v.*)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

If keyless signing cannot run, the publish fails. A green publish always
implies a signed digest and a release job that produced its signature bundles.

Single-binary tarballs are checksummed but not signed. The release workflow
can adopt the same cosign steps later.

## Supply-chain gates

`ci.yml` runs two scanners alongside the build gates:

| Job | Tool | Scope |
|---|---|---|
| `secret-scan` | gitleaks 8.30.1 | Full git history, checksum-verified download |
| `sast` | semgrep 1.187.0 | TypeScript and JavaScript under `web/src`, error severity |

Both start observe-only. A finding is reported but does not fail the merge
until one green cycle on `main` is recorded. At that point, remove
`continue-on-error` and make the gate blocking.

Allowlists are the only sanctioned way to accept a finding:

- `.gitleaks.toml` entries are path-scoped, carry a reason, and are reviewed
  like code. A real credential is rotated, never allowlisted.
- `.trivyignore.yaml` entries carry a statement and an expiry date.
- Semgrep false positives use `# nosemgrep: <rule-id>` with a one-line reason.

Semgrep's rule packs have no Rust coverage. The Rust crates are covered by
`clippy`, `cargo-deny`, and `cargo-audit`. Gitleaks sees committed history
only, which is why provider keys are never baked into the image.

## Multi-arch

Both the application image and the `mariner-ffmpeg` artifact are published
as multi-arch manifest lists for `linux/amd64` and `linux/arm64`. Each
architecture builds and smoke-tests on its native GitHub-hosted runner
(`ubuntu-latest` for amd64, `ubuntu-24.04-arm` for arm64) — no QEMU compile
— then per-arch digests are merged into the tagged manifest list by
`docker buildx imagetools create`. Trivy scans both architectures before
the merged digest is signed.

The `mariner-ffmpeg` artifact must be republished as a multi-arch manifest
list before enabling arm64 app publishes. Intel QSV/oneVPL runtime packages
(`intel-media-va-driver`, `libvpl2`, `libmfx-gen1.2`) and `libvpl-dev` are
amd64-only in Debian trixie; both Dockerfiles gate them by `TARGETARCH`.
The arm64 artifact carries VAAPI, V4L2-M2M, NVENC/NVDEC, and the software
codecs. The app Dockerfile asserts the copied `ffmpeg` ELF machine matches
`TARGETARCH` before running it, so an architecture mismatch fails the build
clearly instead of surfacing as a qemu loader error.

## Cutting a release

The order matters and is manual:

1. Move the `## [Unreleased]` entries in `CHANGELOG.md` under a new
   `## [X.Y.Z]` heading. The heading must match exactly; the publish workflow
   extracts that section as the GitHub release body.
2. Record the release's cross-version upgrade fixture before tagging:
   `python3 scripts/build-upgrade-fixtures.py --record-release vX.Y.Z`, then
   `python3 scripts/build-upgrade-fixtures.py --check` and
   `bash scripts/verify/migration-upgrade.sh`. Commit the fixture/manifest
   changes with the release prep. (A release with an unchanged migration set
   maps to the existing fixture without adding a duplicate file.)
3. Run `bash scripts/release.sh --version X.Y.Z`. The script reads the version
   from `crates/mariner/Cargo.toml`, builds each target, packages the tarball,
   smoke-tests the host build, and writes `dist/SHA256SUMS.txt` and
   `dist/RELEASE_NOTES.md`. The host smoke tests include
   `scripts/backup-restore-drill.sh` (automated binary-level backup create →
   restore verification); `--skip-smoke` is the only way to skip it.
4. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`. The tag runs the
   publish workflow, which creates or updates the GitHub release and attaches
   the SBOM and signature assets.
5. Upload the tarballs and `SHA256SUMS.txt` from `dist/` to the release.

Tarballs are not built in CI, so the release stays incomplete until step 5.
If `CHANGELOG.md` has no section for the tag, the workflow falls back to
GitHub's generated notes instead of failing.

## The ffmpeg decision

Docker bundles ffmpeg. The single binary does not. Both paths are deliberate.

Vendoring ffmpeg into the binary would force a choice between two costs:

- **Licensing.** Mariner is dual-licensed MIT and Apache-2.0. Shipping a GPL
  ffmpeg build in the same artifact would make the bundle as a whole GPL,
  which is incompatible with the project's licensing intent. Maintaining a
  custom LGPL-only build is a permanent maintenance burden.
- **Duplication.** The Docker image already provides a batteries-included
  path. The single binary is explicitly the path where the operator manages
  system dependencies.

The binary checks `ffmpeg` and `ffprobe` on `PATH` at startup. If either is
missing it prints a plain-language banner and exits non-zero, instead of
failing later on the first probe, transcode, or subtitle request.
