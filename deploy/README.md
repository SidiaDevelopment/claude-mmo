# The server for players

One rented Linux server runs everything in `compose.yaml`, hands out the
launcher and the releases, and saves the database every day. It is run from the
PC where the game is made, over SSH; nothing is built on the server.

## Preparing the server

1. **Rent** a server with an ordinary processor (x86_64, not ARM), Ubuntu 24.04
   and 40 GB of disk or more. 2 GB of memory is
   plenty for a few players: with one connected, all containers together took 140 MB.
   That was with two cores; the nine there are now take more, which has not been measured.
   A server that already runs something else will do if the ports below are free;
   `setup` checks that.
2. **A name**: at the provider of your domain, add an `A` record such as
   `play.example.com` with the address of the server. The name is built into the
   game and the launcher, so choose one that you will keep. The server behind
   it can change at any time.
3. **SSH with a key**, not a password. `ssh-keygen` makes one if you have none;
   most providers ask for the contents of `~\.ssh\id_ed25519.pub` when renting.
4. **Docker**, once, on the server:

   ```
   apt update && apt install -y docker.io docker-compose-v2
   ```

   Whoever logs in must be `root` or in the group `docker`.
5. **Ports** to open if the provider has a firewall in front:

   | Port | For |
   |---|---|
   | 22 TCP | SSH |
   | 80, 443 TCP | the launcher and the releases; 80 is also needed to get the certificate |
   | 8443 TCP | login |
   | 4433 **UDP** | the game |

   A firewall on the server itself (`ufw`) does not stop ports that Docker opens.

## Setting up and updating

```powershell
scripts\mmo.ps1 server setup play.example.com --ssh root@play.example.com
scripts\mmo.ps1 release 0.1
scripts\mmo.ps1 server update
```

`setup` makes the certificate of the game and the passwords, once. After it,
`release` builds for this server by itself.

`update` builds the servers, uploads them and what is new of the release, and
switches over. Players are thrown out for that moment. In this order:

1. The game is stopped (the cores save every character), the database is saved.
2. The new version starts. It has a folder and images of its own.
3. Only when everything is healthy do launchers see the new game.

If the new version does not start, the one before is started again and players
keep the old game. If the new version had already changed the database, the old
one cannot start with it; then restore the backup that step 1 made.

`update` refuses when the game data or the protocol are not those of the
release: players would see wrong prices and quests. A change that is only in
the servers needs no new release.

## Looking after it

| Command | |
|---|---|
| `scripts\mmo.ps1 server status` | containers, memory, disk, newest backup |
| `scripts\mmo.ps1 server logs core-a6` | the last lines, of all or one |
| `scripts\mmo.ps1 server backup` | save the database now |
| `scripts\mmo.ps1 server fetch-backups` | copy new backups to `backups\server` on this PC |
| `scripts\mmo.ps1 server fetch-backups --daily` | the same from now on every day at noon, as a task of Windows |
| `scripts\mmo.ps1 server restore <file>` | go back to a backup; what was there is saved first |

Backups on the server: one a day (the newest 14 are kept), one before every
update and restore (10), and those made by hand (all). A backup that is only
on the server is lost with it, so **use `--daily`**. The container `backup` is
"unhealthy" when there is none of the last 26 hours.

They hold names and password hashes of the players: treat them so.

## What is where

* On this PC, in `~\.mmo-release`: the keys of the releases, and in `server\` the
  name of the server and its certificate. **Keep a copy.** With a lost
  certificate every player needs a new release.
* On the server, in `~/mmo`: `.env` (passwords, made there), `certs`,
  `versions` (the running one and the one before), `downloads`, `backups`.

The game trusts only the certificate that `setup` made; it does not run out.
The download page has an ordinary public one, which Caddy fetches and renews.

**Moving to another server:** point the name at it, run `setup` with the new
address, `update`, upload the newest backup to `mmo/backups` and `restore` it.
