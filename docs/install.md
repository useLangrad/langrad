# Installing, updating and removing

## Installers

The [download page](https://uselangrad.github.io/langrad-app/) has them for every system. They need no login.

| File | For |
|---|---|
| `Langrad-mac.dmg` | Mac with macOS 13 or newer, Apple or Intel processor. Open it and drag Langrad to Applications |
| `Langrad-windows-setup.exe` | Windows, for the current user, without administrator rights |
| `Langrad-linux.AppImage` | Linux on x86_64, runs without installing |
| `Langrad-linux.deb` | Ubuntu 22.04, Debian 12 and newer on x86_64: `sudo apt install ./Langrad-linux.deb` |

They are not signed with an Apple or Windows certificate, so both systems warn at the first start. Each release was installed and opened on all three systems by an automatic run, but nobody has tried the Windows one on a normal PC yet.

**What works where:** chat, smaller copies and export work on all three. Repairing code and learning at night work only on a Mac; on Linux and Windows, Langrad refuses them and says so.

## With one line in the terminal

**This does not work yet:** the releases so far have no signature, and the scripts install nothing without one. From the first signed release on:

```sh
curl -fsSL https://github.com/useLangrad/langrad-app/releases/latest/download/install.sh | sh
```

In PowerShell on Windows:

```powershell
irm https://github.com/useLangrad/langrad-app/releases/latest/download/install.ps1 | iex
```

The scripts in the source code refuse everything, because they have no release key in them. The repository with the source code, `useLangrad/langrad`, is private; its releases need a GitHub login, which the scripts do not have. If you have access, download a signed release and name the folder:

```sh
gh release download -R useLangrad/langrad -D langrad-release
sh langrad-release/install.sh --from langrad-release
```

| Mac and Linux | Windows | What it does |
|---|---|---|
| no option | no option | Installs the newest release, or updates to it |
| `--version 1.2.3` | `-Version 1.2.3` | Installs this release. One older than the installed is refused |
| `--from PLACE` | `-From PLACE` | Takes the release from a folder or another https address |
| | `-AddToPath` | Adds Langrad to your own `PATH` |
| `--uninstall` | `-Uninstall` | Removes the program and keeps your data |
| `--uninstall --delete-data` | `-Uninstall -DeleteData` | Also erases `.langrad` in your user folder: models, workers and chats |

To give options to the one-line commands:

```sh
curl -fsSL ADDRESS/install.sh | sh -s -- --uninstall
```

```powershell
& ([scriptblock]::Create((irm ADDRESS/install.ps1))) -Uninstall
```

On Mac and Linux the program goes to `~/.local/share/langrad`, with a link in `~/.local/bin`. On a Mac the app appears in the `Applications` folder of your home folder, on Linux in the menu. On Windows it goes to `%LOCALAPPDATA%\Programs\Langrad\app`. No administrator rights are used, and the settings of your shell are not changed. These are separate from the installers above, so use one or the other.

The scripts need `ssh-keygen`, part of OpenSSH. A Mac has it. On Windows, if it is missing, add "OpenSSH Client" in Settings, System, Optional features.

## What the scripts check

1. The list `langrad-files.txt` must be signed with the release key, which is inside the script.
2. The download must have the digest in that list. It is unpacked only after that.
3. The release must be for this system, and not older than what is or was installed.
4. Every file must match the list inside the release.
5. The new program must start and say its version.

If any of this fails, the installed version stays. If a script is stopped in the middle, the old or the new version works, and running it again finishes the job. The version before the current one is kept, so Langrad can go back to it.

The script itself comes over https from GitHub. To be sure what you run, download it and read it first.

## What was tried

The script for Mac and Linux is tested on a Mac only, with a test key, small test programs and a temporary home folder: installing, updating, repeating, repairing, removing, changed, cut off, older and wrong releases, two at once, and stopping it at many steps. It has not run on Linux. The Windows script has not run at all yet.
