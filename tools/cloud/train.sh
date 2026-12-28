#!/bin/bash
# Send the committed source to a rented machine, train there, and keep copying
# checkpoints back. Does not rent or delete machines.
# usage: tools/cloud/train.sh HOST PORT KEY_FILE LOCAL_FOLDER SETTINGS
# SETTINGS is a file in tools/cloud without its ending, such as learning-test
set -euo pipefail
host=$1 port=$2 key=$3 local=$4 settings=$5
[ -f "$(dirname "$0")/$settings.txt" ]
mkdir -p "$local"
opts=(-i "$key" -o IdentitiesOnly=yes -o ConnectTimeout=15 -o ServerAliveInterval=15
      -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$local/known_hosts")
on() { ssh "${opts[@]}" -p "$port" "root@$host" "$@"; }
# A checkpoint is written elsewhere and then renamed, so a copy is always whole.
# Exit code 1 only means the log grew while it was read. Checkpoints of finished
# runs are no longer needed.
pull() {
    on 'cd langrad && mkdir -p runs && skip=() &&
        for d in runs/*/; do
            [ -f "$d/adapter.safetensors" ] && skip+=(--exclude="${d%/}/checkpoint.safetensors")
        done
        tar cf - --warning=no-file-changed --exclude="*.partial" "${skip[@]}" runs || [ $? -eq 1 ]' \
        > "$local/pull.tar" && tar xf "$local/pull.tar" -C "$local" && rm "$local/pull.tar"
}

if ! on 'test -f langrad/job.pid && kill -0 $(cat langrad/job.pid)' 2>/dev/null; then
    git archive --format=tar.gz HEAD | on 'mkdir -p langrad && tar xzf - -C langrad'
    if [ -d "$local/runs" ]; then
        tar cf - -C "$local" runs | on 'tar xf - -C langrad'
    fi
    on "cd langrad && (setsid nohup bash tools/cloud/remote.sh $settings > job.log 2>&1 & echo \$! > job.pid)"
fi
while true; do
    sleep 60
    state=$(on 'tail -n 1 langrad/job.log' || echo "cannot reach the machine")
    echo "$(date -u +%H:%M) $state"
    pull || echo "copy failed; will try again"
    case "$state" in
        "JOB FINISHED") (cd "$local/runs" && shasum -a 256 -c SHA256SUMS) && exit 0; exit 1 ;;
        "JOB FAILED"*) on 'tail -n 30 langrad/job.log'; exit 1 ;;
    esac
done
