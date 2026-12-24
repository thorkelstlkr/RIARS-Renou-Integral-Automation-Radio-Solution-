# Releasing RIARSCast

RIARS and RIARSCast share this repository and nothing else in their releases: each has its own version, notes and downloads.

| | RIARS | RIARSCast |
|---|---|---|
| Version | `[workspace.package]` in `Cargo.toml` | `crates/riarscast/Cargo.toml` |
| Tag | `v0.10.0` | `riarscast-v0.10.0` |
| Workflow | `release.yml` | `riarscast-release.yml` |
| What it makes | installers and riars-server | three images on ghcr.io and `riarscast-docker.tar.gz` |
| Notes | written in the release | `CHANGELOG.md` in this folder |

The images carry the riars-server of the same commit, whatever its version.

## Steps

1. Raise the version in `crates/riarscast/Cargo.toml` (and `Cargo.lock`) and in the two `website/**/riarscast.html` pages. Never lower it: a backup made by a higher version is refused.
2. Write its notes in `CHANGELOG.md`, under `## <version>`.
3. Merge, then push the tag `riarscast-v<version>`. The workflow builds the images, installs them as a user would and leaves a draft release.
4. Publish the draft, keeping **Set as a pre-release** on. "Latest" must stay a release of RIARS: the downloads of the website and the update check of the app use it.

The website is published on merge, with the link to the new version: tag and publish right after merging.

## The first time

GitHub creates the three packages (`riarscast`, `riarscast-icecast`, `riarscast-caddy`) as private. Before publishing the first draft, make each one public in its package settings; otherwise nobody can download the images. It is done once.
