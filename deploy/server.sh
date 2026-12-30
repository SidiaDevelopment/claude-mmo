#!/bin/bash
# Runs on the server, in the folder ~/mmo. Called by `scripts\mmo.ps1 server`
# on the PC; works by hand as well.
#
#   server.sh first <name>      make .env and the folders, once
#   server.sh switch <version>  go to a version that was uploaded
#   server.sh backup            save the database now
#   server.sh restore <file>    replace the database with a file in backups/
#   server.sh status | logs [service]
set -euo pipefail
cd "$(dirname "$0")"
umask 077

GAME="gateway chat social core-a0 core-a1 core-a2 core-a3 core-a4 core-a5 core-a6 core-a7 core-a8 keeper world login"

setting() { sed -n "s/^$1=//p" .env; }

set_setting() {
    local rest
    rest=$(grep -v "^$1=" .env || true)
    printf '%s\n%s=%s\n' "$rest" "$1" "$2" > .env.new
    mv .env.new .env
}

secret() { od -An -N"$1" -tx1 /dev/urandom | tr -d ' \n'; }

start() { docker compose up -d --no-build --remove-orphans --wait --wait-timeout 240; }

save() {
    # Also when everything was stopped before.
    docker compose up -d --no-build --wait postgres &&
        docker compose run --rm -T --no-deps --entrypoint /backup.sh backup once "$1"
}

one_at_a_time() {
    exec 9> .lock
    flock -n 9 || { echo "another update or restore is running" >&2; exit 1; }
}

case "${1:-}" in
first)
    mkdir -p certs downloads/packs backups versions incoming
    chmod 700 .
    # The services in the containers are other users, and must read these.
    chmod 755 certs downloads downloads/packs versions
    chmod 644 certs/*
    if [ ! -e .env ]; then
        cat > .env <<END
# Made by server.sh. Holds the passwords; keep it on the server.
COMPOSE_PROJECT_NAME=mmo
COMPOSE_FILE=compose.yaml:compose.server.yaml
POSTGRES_PASSWORD=$(secret 24)
INTERNAL_SECRET=$(secret 32)
PUBLIC_GATEWAY_ADDR=$2:4433
MMO_SITE=$2
MMO_USER=$(id -u):$(id -g)
IMAGE_TAG=none
DATA_DIR=./versions/none/data
END
        echo "Made .env with new random passwords."
    fi
    ;;
switch)
    version=$2
    one_at_a_time
    [ -d "versions/$version/data" ] || { echo "version $version was not uploaded" >&2; exit 1; }
    docker load -q -i "incoming/$version.tar" > /dev/null
    rm "incoming/$version.tar"
    chmod -R a+rX "versions/$version" downloads

    before=$(setting IMAGE_TAG)
    if [ "$before" != none ]; then
        echo "Stopping the game and saving the database"
        # Stopped first: the cores then have written every character.
        docker compose stop $GAME
        if ! save "before-$(date +%Y%m%d-%H%M%S)-$version.dump"; then
            echo "The database could NOT be saved. Nothing was updated; starting the game again." >&2
            start
            exit 1
        fi
    fi
    cp "versions/$version/"{compose.yaml,compose.server.yaml,Caddyfile,backup.sh} .
    chmod 644 Caddyfile; chmod 755 backup.sh
    set_setting IMAGE_TAG "$version"
    set_setting DATA_DIR "./versions/$version/data"
    if ! start; then
        docker compose ps -a
        docker compose logs --tail 15 $GAME migrate
        echo "Version $version DID NOT START. Players have not been given the new game." >&2
        if [ "$before" != none ]; then
            echo "Going back to $before" >&2
            cp "versions/$before/"{compose.yaml,compose.server.yaml,Caddyfile,backup.sh} .
            chmod 644 Caddyfile; chmod 755 backup.sh
            set_setting IMAGE_TAG "$before"
            set_setting DATA_DIR "./versions/$before/data"
            if start; then
                echo "$before is running again." >&2
            else
                echo "$before does not start either. If the new version changed the database," >&2
                echo "go back to the newest backups/before-... with: server restore <file>" >&2
            fi
        fi
        exit 1
    fi
    # The website reads its settings only at its start.
    docker compose restart downloads
    # Only now do launchers see the new game.
    if [ -e incoming/stable.release ]; then mv incoming/stable.release downloads/stable.release; fi

    # The version before stays, for going back.
    for old in versions/*/; do
        old=$(basename "$old")
        if [ "$old" != "$version" ] && [ "$old" != "$before" ]; then
            docker images --format '{{.Repository}}:{{.Tag}}' | grep "^mmo/.*:$old$" | xargs -r docker rmi > /dev/null || true
            rm -rf "versions/$old"
        fi
    done
    docker compose ps
    ;;
backup)
    one_at_a_time
    save "hand-$(date +%Y%m%d-%H%M%S).dump"
    ;;
restore)
    one_at_a_time
    file=$(basename "$2")
    [ -s "backups/$file" ] || { echo "there is no backups/$file" >&2; exit 1; }
    docker compose stop $GAME
    save "before-$(date +%Y%m%d-%H%M%S)-restore.dump"
    # Into an empty database: nothing of a newer version stays behind.
    docker compose exec -T postgres psql -q -U mmo -d postgres -v ON_ERROR_STOP=1 \
        -c "DROP DATABASE IF EXISTS mmo_restore" -c "CREATE DATABASE mmo_restore OWNER mmo"
    docker compose exec -T postgres pg_restore -U mmo -d mmo_restore --no-owner --exit-on-error < "backups/$file"
    docker compose exec -T postgres psql -q -U mmo -d postgres -v ON_ERROR_STOP=1 \
        -c "DROP DATABASE mmo WITH (FORCE)" -c "ALTER DATABASE mmo_restore RENAME TO mmo"
    start
    echo "The database is back at $file. What was there before is in backups/ too."
    ;;
status)
    docker compose ps -a
    echo
    docker stats --no-stream --format 'table {{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}'
    echo
    free -m | sed -n 1,2p
    df -h . | tail -1
    echo "Version: $(setting IMAGE_TAG)   Newest backup: $(ls -1t backups | grep 'dump$' | head -1)"
    ;;
logs)
    shift
    docker compose logs --tail 200 "$@"
    ;;
*)
    sed -n '2,11p' "$0"
    exit 1
    ;;
esac
