# Signed releases

A push to `main` that raises the version in `Cargo.toml` publishes a release with the installers; see "Making installers" in the [README](../README.md). This page is about what is added when there is a release key: signed updates, the install scripts and the list of all parts. Without a key these are left out, and the workflow says so. No signed release has been made yet.

## Once: the release key

The key signs every release, and every installed Langrad checks updates with it. Make it on a computer you trust, with OpenSSL 3 (not the one from Apple):

```sh
openssl genpkey -algorithm ed25519 -outform DER -out release-key
openssl pkey -inform DER -in release-key -pubout -outform DER | tail -c 32 | xxd -p -c 32
```

- Keep `release-key` outside every repository, with a copy offline. If it is lost, installed programs can never update again. If it is stolen, somebody else can sign updates.
- In the settings of the GitHub repository, under Secrets and variables, Actions, save the output of `base64 < release-key` as the secret `LANGRAD_RELEASE_KEY`, and the 64 characters that the second command prints as the variable `LANGRAD_UPDATE_KEY`.

Programs that were built before that cannot update themselves. Their users have to install once by hand.

To change the key later, publish one last release that is signed with the old key and built with the new `LANGRAD_UPDATE_KEY`. This needs a change to the workflow, which normally refuses a key that does not fit.

## What the workflow adds

| File | What it is |
|---|---|
| `langrad-PLATFORM.tar.gz`, `.json`, `.sig` | The same programs as in the installers, for updates and the install scripts |
| `install.sh`, `install.ps1` | The scripts with the public key put in |
| `langrad-parts.cdx.json` | Every library with its digest and licence, as CycloneDX |
| `langrad-files.txt`, `langrad-files.txt.sshsig` | The digests of all files, the installers included, and their signature |

`PLATFORM` is `macos-aarch64`, `macos-x86_64`, `linux-x86_64` or `windows-x86_64`. The job stops if the updater inside Langrad would refuse the result, and it installs the Linux programs once with the finished script.

`tools/publish.sh` puts these files into the public repository together with the installers.

## Before a release

```sh
cargo run -p xtask -- release-check --all
```

It lists what is wrong and what it could not check. For the check of the key, set `LANGRAD_UPDATE_KEY` and `LANGRAD_UPDATE_URL` to the values in `.github/workflows/installers.yml` first.

## An Apple certificate

`tools/mac-app.sh` signs the app for all Macs and has it notarised if the names at its top are set. The workflow does not do this yet.

## By hand

```sh
cargo run -p xtask -- package linux-x86_64 FOLDER_WITH_THE_PROGRAMS signing
cargo run -p xtask -- sign signing /safe/place/release-key    # the result is in signing/release
```

Finished installers in `signing/downloads` are added to the signed list. `signing/changes.txt` says what is new; people read it before they update.
