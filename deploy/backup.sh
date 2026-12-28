#!/bin/bash
# Runs in the container "backup": saves the database once a day (UTC) into
# backups/ and keeps the newest 14. By hand: `backup.sh once <name>`.
set -euo pipefail
umask 077
cd /backups

save() {
    pg_dump -Fc -f "$1.part"
    # A dump that cannot be read is no backup.
    pg_restore --list "$1.part" > /dev/null
    mv "$1.part" "$1"
    echo "saved $1"
}

# By number, not by age: when saving fails for weeks, the old ones stay.
keep() {
    ls -1 | grep "^$1-.*\.dump$" | sort -r | tail -n "+$(($2 + 1))" | xargs -r rm -- || true
}

if [ "${1:-}" = once ]; then
    save "$2"
    exit
fi

trap 'exit 0' TERM
while true; do
    today="daily-$(date +%F).dump"
    if [ ! -e "$today" ]; then
        if save "$today"; then
            keep daily 14
            keep before 10
            # Of attempts that broke off.
            find . -name '*.part' -mmin +60 -delete
        else
            echo "the backup FAILED; trying again in 10 minutes"
        fi
    fi
    sleep 600 & wait $!
done
