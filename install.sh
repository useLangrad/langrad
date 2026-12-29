#!/bin/sh
# Installs, updates or removes Langrad for the current user on macOS and Linux.
#
#   sh install.sh                    install, or update to the newest release
#   sh install.sh --version 1.2.3    install this release
#   sh install.sh --from PLACE       take the release from a folder or an https address
#   sh install.sh --uninstall        remove the program and keep your data
#   sh install.sh --uninstall --delete-data
#                                    also erase ~/.langrad: models, workers and chats
#
# The program goes to ~/.local/share/langrad, in the layout that crates/update
# describes, with a link in ~/.local/bin. No administrator rights are needed.
set -eu
umask 022

# The public key that releases are checked with. It is put here when a release
# is made. Without it nothing is installed.
KEY=""

SITE="https://github.com/useLangrad/langrad-app/releases"
LIST_LIMIT=65536
ARCHIVE_LIMIT=1073741824

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

# Everything is in functions and the last line starts it, so half a script does nothing.
main() {
    from="" version="" uninstall="" delete_data=""
    while [ $# -gt 0 ]; do
        case $1 in
            --from) [ $# -ge 2 ] || die "--from needs a folder or an address"; from=$2; shift ;;
            --version) [ $# -ge 2 ] || die "--version needs a version such as 1.2.3"; version=$2; shift ;;
            --uninstall) uninstall=yes ;;
            --delete-data) delete_data=yes ;;
            -h | --help) usage; return ;;
            *) die "unknown option $1; try --help" ;;
        esac
        shift
    done
    case ${HOME:-} in /?*) ;; *) die "HOME is not set to your home folder" ;; esac
    [ -d "$HOME" ] || die "your home folder $HOME does not exist"
    [ -z "${SUDO_USER:-}" ] || die "run this without sudo; it installs only for you"

    case $(uname -s) in
        Darwin) os=macos program=Langrad.app/Contents/MacOS/langrad ;;
        Linux) os=linux program=langrad ;;
        *) die "this script is for macOS and Linux; on Windows use install.ps1" ;;
    esac
    root=$HOME/.local/share/langrad
    bin=$HOME/.local/bin/langrad
    app=$HOME/Applications/Langrad.app
    entry=$HOME/.local/share/applications/langrad.desktop
    if [ $os = macos ]; then
        login=$HOME/Library/LaunchAgents/sh.accuard.langrad.login.plist
    else
        login=${XDG_CONFIG_HOME:-$HOME/.config}/autostart/langrad.desktop
    fi

    if [ -n "$uninstall" ]; then
        remove_all
    else
        [ -z "$delete_data" ] || die "--delete-data works only together with --uninstall"
        install
    fi
}

usage() {
    say "usage: install.sh [--version 1.2.3] [--from FOLDER_OR_ADDRESS]
       install.sh --uninstall [--delete-data]"
}

install() {
    [ -n "$KEY" ] || die "this copy of the script has no release key, so it cannot check a release. Nothing was installed. Use the install.sh that belongs to a release, or build Langrad from its source."
    for tool in ssh-keygen tar gzip awk sed; do
        command -v $tool >/dev/null || die "$tool is needed to check and unpack the release; install it first (ssh-keygen is part of OpenSSH)"
    done
    case $(uname -m) in
        arm64 | aarch64) arch=aarch64 ;;
        x86_64 | amd64) arch=x86_64 ;;
        *) die "there is no release for a $(uname -m) processor" ;;
    esac
    # A translated terminal on an Apple computer reports an Intel processor.
    if [ $os = macos ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        arch=aarch64
    fi
    platform=$os-$arch
    [ -z "$version" ] || plain_version "$version" || die "$version is not a version such as 1.2.3"
    case $from in
        "") if [ -n "$version" ]; then from=$SITE/download/v$version; else from=$SITE/latest/download; fi ;;
        https://* | http://127.0.0.1:* | http://localhost:*) ;;
        http://*) die "the address must start with https://" ;;
        *) from=$(cd "$from" 2>/dev/null && pwd) || die "the folder given with --from does not exist" ;;
    esac
    ours "$bin" || die "$bin exists and is not from this script; move it away first"
    [ $os = linux ] || ours "$app" || die "$app exists and is not from this script; move it away first"

    tmp=$(mktemp -d)
    staged=""
    trap clean EXIT
    trap 'exit 130' HUP INT TERM

    archive=langrad-$platform.tar.gz
    fetch langrad-files.txt $LIST_LIMIT ||
        die "there is no signed release at $from, or it cannot be reached. Nothing was installed. If the place needs a login, download the files yourself and use --from FOLDER."
    fetch langrad-files.txt.sshsig $LIST_LIMIT || die "the release at $from is not signed. Nothing was installed."
    say "langrad-release ssh-ed25519 $KEY" >"$tmp/key"
    ssh-keygen -Y verify -f "$tmp/key" -I langrad-release -n langrad-release \
        -s "$tmp/langrad-files.txt.sshsig" <"$tmp/langrad-files.txt" >/dev/null 2>&1 ||
        die "the signature is wrong; the release was not accepted. Nothing was installed."
    digest=$(awk -v name="$archive" '$2 == name { print $1 }' "$tmp/langrad-files.txt")
    [ -n "$digest" ] || die "this release has nothing for $platform"
    say "Downloading $archive"
    fetch "$archive" $ARCHIVE_LIMIT || die "$archive could not be downloaded completely. Nothing was installed."
    say "$digest  $tmp/$archive" | sums_match ||
        die "$archive is damaged or was changed; it was not accepted. Nothing was installed."

    mkdir -p "$root/versions"
    cd "$root"
    lock
    recover
    # Unpacked only after its digest was found right.
    staged=yes
    mkdir versions/.incoming
    tar -xzf "$tmp/$archive" -C versions/.incoming || die "$archive could not be unpacked; is the disk full?"
    manifest=versions/.incoming/release.json
    new=$(json version $manifest)
    plain_version "$new" || die "the release does not say which version it is"
    [ "$(json platform $manifest)" = "$platform" ] ||
        die "the release is for $(json platform $manifest), this is $platform. Nothing was installed."
    [ -z "$version" ] || [ "$version" = "$new" ] || die "asked for version $version, but the release is $new"
    complete versions/.incoming || die "the files of the release do not match its list. Nothing was installed."

    if [ -n "$current" ] && [ "$new" = "$current" ]; then
        if complete "versions/$new"; then
            rm -rf versions/.incoming
            point "$new"
            connect
            say "Langrad $new is already installed and complete."
            return
        fi
        say "The installed files of $new were damaged; replacing them."
        starts versions/.incoming || die "version $new does not start on this computer"
        rm -rf "versions/${new:?}"
        mv versions/.incoming "versions/$new"
        point "$new"
        connect
        say "Langrad $new was repaired."
        return
    fi
    if [ -n "$current" ]; then
        newer "$new" "$current" || die "version $new is older than the installed $current. Nothing was changed."
        ! newer "$newest" "$new" || die "version $new is older than $newest, which was installed before. Nothing was changed."
    fi
    starts versions/.incoming || die "version $new does not start on this computer. Nothing was changed."
    # After going back, the version that was left may still be here.
    rm -rf "versions/${new:?}"
    mv versions/.incoming "versions/$new"
    previous=null trial=passed
    # The window goes back to the old version if the new one does not work.
    [ -z "$current" ] || previous="\"$current\"" trial=new
    [ -z "$left" ] && left=null || left="\"$left\""
    printf '{\n  "current": "%s",\n  "previous": %s,\n  "newest": "%s",\n  "trial": "%s",\n  "left": %s\n}' \
        "$new" "$previous" "$new" $trial "$left" >.state-new
    sync
    # This step decides: before it the old version counts, after it the new one.
    mv -f .state-new state.json
    old=$current
    point "$new"
    connect
    if [ -n "$old" ]; then say "Langrad was updated from $old to $new."; else say "Langrad $new is installed."; fi
    hint
}

clean() {
    rm -rf "${tmp:?}"
    [ -z "$staged" ] || rm -rf "${root:?}/versions/.incoming"
}

# What an interrupted run left behind is finished or removed, as crates/update does.
recover() {
    current="" previous="" newest="" left=""
    if [ -f state.json ]; then
        current=$(json current state.json)
        previous=$(json previous state.json)
        newest=$(json newest state.json)
        left=$(json left state.json)
        { plain_version "$current" && plain_version "$newest"; } ||
            die "$root/state.json is damaged. Run this script with --uninstall and install again; your data stays."
        if [ -d "versions/$current/files" ]; then point "$current"; fi
    elif [ -e current ] || [ -L current ]; then
        die "$root/state.json is missing. Run this script with --uninstall and install again; your data stays."
    fi
    rm -rf versions/.incoming .state-new .current-new
    for dir in versions/*; do
        name=${dir#versions/}
        if plain_version "$name" && [ "$name" != "$current" ] && [ "$name" != "$previous" ]; then
            rm -rf "versions/${name:?}"
        fi
    done
}

# Only one update at a time. The system frees the lock when this script ends.
lock() {
    exec 9>.lock
    if command -v flock >/dev/null; then
        flock -n 9 || die "another update is running"
    elif command -v perl >/dev/null; then
        perl -e 'open(my $f, ">&=", 9) or exit 1; exit(flock($f, 6) ? 0 : 1)' || die "another update is running"
    else
        die "flock or perl is needed, so that two updates cannot run at once"
    fi
}

fetch() {
    case $from in
        http*)
            (
                # Ends a download that is bigger than any release, whatever the server says.
                ulimit -f $(($2 / 512 + 1))
                curl -fsSL --proto '=https,http' --proto-redir '=https' --connect-timeout 20 \
                    --speed-limit 100 --speed-time 30 --retry 2 -o "$tmp/$1" "$from/$1"
            ) 2>/dev/null || return 1
            ;;
        *) { [ -f "$from/$1" ] && cp "$from/$1" "$tmp/$1"; } || return 1 ;;
    esac
    [ "$(($(wc -c <"$tmp/$1")))" -le "$2" ]
}

sums_match() {
    if command -v sha256sum >/dev/null; then sha256sum -c - >/dev/null 2>&1; else shasum -a 256 -c - >/dev/null 2>&1; fi
}

# Reads a value of the outer level. The files are written by our own tools,
# with one value on each line.
json() { sed -n "s/^  \"$1\": \"\\([A-Za-z0-9._-]*\\)\",\\{0,1\\}\$/\\1/p" "$2" | head -n 1; }

plain_version() {
    printf '%s\n' "$1" | grep -Eqx '(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})'
}

newer() {
    printf '%s.%s\n' "$1" "$2" | awk -F. '{ for (i = 1; i < 4; i++) if ($i != $(i + 3)) exit !($i + 0 > $(i + 3) + 0); exit 1 }'
}

# Every file of the list is there with the right content.
complete() {
    list=$(awk -F'"' '/^      "path": "/ { path = $4 } /^      "sha256": "/ { print $4 "  files/" path }' "$1/release.json" 2>/dev/null) || return 1
    [ -n "$list" ] || return 1
    (cd "$1" && printf '%s\n' "$list" | sums_match)
}

starts() {
    said=$("$1/files/$program" --version 2>&1 </dev/null) || { say "$said" >&2; return 1; }
    [ "$said" = "langrad $new" ] || { say "it said: $said" >&2; return 1; }
}

point() {
    rm -f .current-new
    ln -s "versions/$1/files" .current-new
    if [ $os = macos ]; then mv -fh .current-new current; else mv -fT .current-new current; fi
}

# True when nothing is there, or a link into our folder.
ours() {
    if [ -L "$1" ]; then
        case $(readlink "$1") in "$root"/*) return 0 ;; *) return 1 ;; esac
    fi
    [ ! -e "$1" ]
}

connect() {
    mkdir -p "$HOME/.local/bin"
    ln -sfn "$root/current/$program" "$bin"
    if [ $os = macos ]; then
        mkdir -p "$HOME/Applications"
        ln -sfn "$root/current/Langrad.app" "$app"
    elif [ -f current/langrad-window ]; then
        case $root in
            *[\"\`\$\\%]*) say "Your home folder has an unusual name, so Langrad was not added to the menu." ;;
            *)
                mkdir -p "${entry%/*}"
                printf '[Desktop Entry]\nType=Application\nName=Langrad\nComment=AI workers you own\nExec="%s"\nIcon=%s\nCategories=Development;Office;\n' \
                    "$root/current/langrad-window" "$root/current/icon.png" >"$entry"
                ;;
        esac
    fi
}

hint() {
    case ":${PATH:-}:" in
        *":$HOME/.local/bin:"*) say "Start with: langrad doctor" ;;
        *)
            say "Start with: $bin doctor"
            say "To type only langrad, add this line to the settings file of your shell:"
            say "  export PATH=\"\$HOME/.local/bin:\$PATH\""
            ;;
    esac
    [ $os = linux ] || say "The window is in the Applications folder of your home folder."
}

remove_all() {
    [ ! -L "$root" ] || die "$root is a link; remove it yourself"
    if [ -d "$root" ]; then
        cd "$root"
        lock
        # Nights that are still planned would start a program that is gone.
        if [ $os = macos ]; then
            for plan in "$HOME"/Library/LaunchAgents/langrad.night.*.plist; do
                [ -f "$plan" ] || continue
                worker=${plan##*/langrad.night.}
                worker=${worker%.plist}
                "current/$program" nights off "$worker" >/dev/null ||
                    die "the nightly learning of $worker could not be switched off. Nothing was removed. Try: $bin nights off $worker"
            done
        fi
    fi
    for link in "$bin" "$app"; do
        if [ -L "$link" ] && ours "$link"; then rm -f "${link:?}"; fi
    done
    if [ -f "$entry" ] && grep -Fqx "Exec=\"$root/current/langrad-window\"" "$entry"; then
        rm -f "${entry:?}"
    fi
    if [ -f "$login" ] && grep -Fq "/.local/share/langrad/current/" "$login"; then rm -f "${login:?}"; fi
    if [ -d "$root" ]; then
        # Only what the installer and the updater made.
        rm -rf versions current state.json .state-new .current-new .lock
        cd "$HOME"
        rmdir "$root" 2>/dev/null || say "$root has other files in it, so the folder was kept."
        say "Langrad was removed."
    else
        say "Langrad is not installed by this script."
    fi
    data=$HOME/.langrad
    if [ -z "$delete_data" ]; then
        [ ! -e "$data" ] || say "Your models, workers and chats are still in $data."
    elif [ -L "$data" ]; then
        die "$data is a link to another place; your data was kept. Erase it yourself"
    elif [ -e "$data" ]; then
        rm -rf "${HOME:?}/.langrad"
        say "Your data in $data was erased."
    fi
    [ -z "${LANGRAD_HOME:-}" ] || say "Data in the folder you chose, $LANGRAD_HOME, was not touched."
}

main "$@"
