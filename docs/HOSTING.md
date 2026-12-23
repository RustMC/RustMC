# Look after a server

How to keep a RustMC server running, updated, backed up and safe. Start with the
[quick start](QUICK_START.md); this page takes over when the server works on your
own computer and others should join. The commands are for Linux.

RustMC is at an early stage. Read [what is missing](STAGE.md) first, and keep
backups.

## What you need

- 64-bit Linux or Windows. The memory and processor time RustMC used in our
  tests are in [BENCHMARKS.md](BENCHMARKS.md).
- Java 25 for the very first start, or the folder `official-26-3` from a
  computer that has it.
- TCP port 25565, open to your players. On a home connection, forward it in the
  router. No other port is needed.

## Run it as a service

As a service, the server starts with the computer and comes back after a crash.
This needs a Linux with systemd, which most have.

1. Make a user for the server and give it the folder with your server, here
   `/opt/rustmc`:

   ```sh
   sudo useradd --system --home-dir /opt/rustmc --shell /usr/sbin/nologin rustmc
   sudo chown -R rustmc:rustmc /opt/rustmc
   ```

2. Write `/etc/systemd/system/rustmc.service`:

   ```ini
   [Unit]
   Description=RustMC Minecraft server
   Requires=rustmc.socket
   After=rustmc.socket network-online.target
   Wants=network-online.target

   [Service]
   User=rustmc
   WorkingDirectory=/opt/rustmc
   ExecStart=/opt/rustmc/rustmc-server nogui
   Sockets=rustmc.socket
   StandardInput=socket
   StandardOutput=journal
   Restart=on-failure
   RestartSec=10
   TimeoutStopSec=60
   NoNewPrivileges=true

   [Install]
   WantedBy=multi-user.target
   ```

3. Write `/etc/systemd/system/rustmc.socket`. It is the console of the server:

   ```ini
   [Unit]
   Description=Console of the RustMC server

   [Socket]
   ListenFIFO=/run/rustmc.console
   SocketMode=0600
   ```

4. Start it, now and with every start of the computer:

   ```sh
   sudo systemctl daemon-reload
   sudo systemctl enable --now rustmc
   ```

| To | Type |
| --- | --- |
| Follow the log | `journalctl -u rustmc -f` |
| Send a command | `echo 'op Steve' \| sudo tee /run/rustmc.console` |
| Stop and save | `sudo systemctl stop rustmc` |
| Start again | `sudo systemctl start rustmc` |

Whoever can write to the console has every right on the server, so keep it for
the administrator.

In Pterodactyl the panel does all of this; see the
[quick start](QUICK_START.md#pterodactyl).

## Backups

Copy the whole folder of the server **while it is stopped**. The world is in
many files, and a copy made while it runs can hold some from before a save and
some from after it.

```sh
sudo systemctl stop rustmc
sudo tar -C /opt -czf /var/backups/rustmc-$(date +%F-%H%M).tar.gz rustmc
sudo systemctl start rustmc
```

To put one back, keep the damaged folder until the old world is up again:

```sh
sudo systemctl stop rustmc
sudo mv /opt/rustmc /opt/rustmc-broken
sudo tar -C /opt -xzf /var/backups/rustmc-2026-12-22-2200.tar.gz
sudo systemctl start rustmc
```

- Keep some backups on another computer. One on the same disk is lost with it.
- Try one now and then: unpack it into another folder, start the server there
  with `--port 25570`, and join.
- After a crash or a power cut nothing has to be put back. Changes since the
  last save are in a journal, which the next start reads.

## Update

1. Read the [changelog](../CHANGELOG.md) for the new version.
2. Stop the server and make a backup.
3. Replace `rustmc-server` with the one from the
   [new release](https://github.com/RustMC/RustMC/releases). Check the download
   against its `.sha256` file with `sha256sum -c`.
4. Start it, look at the log and join.

To go back, put the backup from step 2 back. Do not open a world with an older
version than the one that saved it last.

## Keep it safe

- **Leave `online-mode=true`.** With `false` anybody can join under any name,
  also under the name of an operator. Use it only where nobody but people you
  trust can reach the server.
- **Whitelist.** For friends, set `white-list=true` and add them with
  `whitelist add <name>`.
- **Few operators.** An operator may use every command, `stop` too. The levels
  are in [COMMANDS.md](COMMANDS.md).
- **Not as root.** The service above runs as a user of its own.
- **Only port 25565.** Leave everything else closed in the firewall, except what
  you need to get in yourself, such as SSH.
- **Newest version.** Only that one gets security fixes.
- **Floods.** RustMC limits how fast one connection may send and drops slow
  ones, but has no limit for one address yet. A provider that filters attacks
  helps against the rest.

If you edit a ban list by hand and make a slip, the server does not start and
names the file, so that nobody on it gets in. Repair it, or move it away to start
without those bans.

Somebody causes trouble? `kick`, `ban` and the whitelist work at once, also from
the console. `ban-ip <name>` keeps out everybody who plays from the same address,
which can be a whole family or school. If they found a hole in RustMC, please
[tell me privately](../SECURITY.md).

## What the server stores about players

| Where | What |
| --- | --- |
| `world/players/data/<uuid>.dat` | Place, inventory, health, experience and game mode |
| `ops.json`, `whitelist.json`, `banned-players.json` | Name and UUID; for bans also who banned them, when and why |
| `banned-ips.json` | Banned IP addresses, who banned them, when and why |
| The log | Name, UUID and IP address at every join, chat messages and commands |

RustMC sends none of this to us. In online mode, Mojang's servers are asked
whether an account is real.

The log is kept by whatever runs the server; for the service above, `journalctl`
decides for how long. If people from outside your home play on the server, tell
them what is stored, and follow the privacy laws that apply to you.

To delete a player's data, stop the server, delete their `.dat` file, take them
off the lists and start again. Backups and old logs still have it until you
delete those too.
