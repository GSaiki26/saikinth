# Saikinth

Saikinth is a fork of the [Modrinth App](https://modrinth.com/app), a desktop application for managing your Minecraft mods. It is built with [Tauri](https://tauri.app/) and [Vue](https://vuejs.org/). It still uses the Modrinth platform for browsing and installing content, but it is not made, endorsed or supported by Rinth, Inc.

<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, server icon and whitelist/operator/ban management, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Modpack layers (e.g. multiple modpacks per instance with version-conflict resolution, followable local modpacks with revisions, per-pack updates)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->

## Development

### Pre-requisites

Before you begin, ensure you have the following installed on your machine:

- [Node.js](https://nodejs.org/en/)
- [pnpm](https://pnpm.io/)
- [Rust](https://www.rust-lang.org/tools/install)
- [Tauri](https://v2.tauri.app/start/prerequisites/)

### Setup

Follow these steps to set up your development environment:

```bash
pnpm install
pnpm app:dev
```

You should now have a development build of the app running with hot-reloading enabled. Any changes you make to the code will automatically refresh the app.

### Linux: libseccomp

On Linux, the client sandbox (`packages/modrinth-sandbox`) links against `libseccomp`. Every binary that includes `theseus` needs the linker name `libseccomp.so`, not only the runtime library `libseccomp.so.2`. This covers `pnpm app:dev`, the app-event binding generator and `cargo test -p theseus`. Install the development package:

```bash
sudo apt install libseccomp-dev   # Debian/Ubuntu
```

Without it, linking fails with `cannot find -lseccomp`. If you can't install the package, point the linker at a symlink instead. Nothing gets installed this way:

```bash
mkdir -p /tmp/seccomp-link
ln -sf /usr/lib/x86_64-linux-gnu/libseccomp.so.2 /tmp/seccomp-link/libseccomp.so
export LIBRARY_PATH=/tmp/seccomp-link${LIBRARY_PATH:+:$LIBRARY_PATH}
```

### App event bindings

Push events from Rust to the frontend (`AppEvent` in `packages/app-lib/src/event/mod.rs`) are the only Rust types with generated TypeScript bindings. The bindings live in `apps/app-frontend/src/generated/app-events/` and are generated with ts-rs and postcard-bindgen. After changing `AppEvent` or a type it contains (for example a new `InstallJobKind`), regenerate them using either of these commands:

```bash
# Writes the bindings when the dev app starts (feature export-app-events)
pnpm app:dev

# Writes the bindings without starting the app
cargo run -p theseus --bin export_app_events --features export-ts
```

Both commands link `theseus`, so on Linux they need `libseccomp.so` (see above). Commit the generated files together with the Rust change.

> [!NOTE]
> The `import_modpack_layer`, `remove_modpack_layer` and `update_modpack_layer` values in `InstallJobKind.ts` and `postcard/index.{d.ts,js}` were added by hand, because the generator couldn't be linked at the time. Regenerate the bindings and check the diff against the hand edits.

Command arguments and return values (`PackLayer`, `LocalServerAccessLists`, …) are not generated. The frontend mirrors them by hand in `apps/app-frontend/src/platform/app-lib/` (for example `modpack-layers/` and `local-servers/`).

### Running the app-lib tests

The unit tests of `packages/app-lib` (crate `theseus`) use in-memory SQLite and temporary folders. They don't need a database or network access:

```bash
SQLX_OFFLINE=true cargo test -p theseus
```

On Linux the test binary needs `libseccomp.so` like any other binary (see [Linux: libseccomp](#linux-libseccomp)), for example through the `LIBRARY_PATH` symlink:

```bash
LIBRARY_PATH=/tmp/seccomp-link SQLX_OFFLINE=true cargo test -p theseus
```

## Local servers

A local server is an instance that runs a dedicated Minecraft server process on this machine instead of the game client. It lives in the same instances folder and database table as client instances and is told apart by its kind:

```sql
-- migrations/20261215120000_instance-kind.sql
ALTER TABLE instances ADD COLUMN kind TEXT NOT NULL DEFAULT 'client'
    CHECK (kind IN ('client', 'local_server'));
```

Existing instances stay `client`. Every instance DTO carries `kind: "client" | "local_server"`, including install candidates (`instance_get_install_candidates`). Local servers are left out of the install candidates for resource packs and shaders, and out of the game-options sync sources.

The backend lives in `packages/app-lib`:

| Path                                   | Responsibility                                                                    |
| -------------------------------------- | --------------------------------------------------------------------------------- |
| `src/api/local_server/mod.rs`          | Public API: create, duplicate, start/stop/kill, console, EULA, content re-enable |
| `src/api/local_server/properties.rs`   | Reading, validating and rewriting `server.properties`                             |
| `src/launcher/server.rs`               | Installing server files and building the server command line                     |
| `src/launcher/server_installer.rs`     | Downloading and running the Forge/NeoForge installer                              |
| `src/state/local_server.rs`            | Process supervision, console streaming and status events                         |

The Tauri commands are in `apps/app/src/api/local_server.rs` (plugin `local-server`).

### Supported loaders

| Loader   | How the server is installed                                                                                             |
| -------- | ----------------------------------------------------------------------------------------------------------------------- |
| Vanilla  | Mojang's dedicated server jar, checked against the SHA-1 in the version manifest                                         |
| Fabric   | Vanilla server jar plus the Fabric loader libraries; started with `KnotServer` and `-Dfabric.gameJarPath`                |
| Forge    | Official installer from `maven.minecraftforge.net`, run with `--installServer`                                          |
| NeoForge | Official installer from `maven.neoforged.net/releases` (including the `net.neoforged:forge` releases for 1.20.1)        |
| Quilt    | Not supported; fails with `local_server_unsupported_loader`                                                             |

The server jar and loader libraries are cached under the app's `meta` directory and shared between servers. A launch description is written next to them (`meta/versions/<version>/<version>-server-launch.json`) so starting a server needs no network access.

### Lifecycle

1. **Create.** `local_server_create` starts an install job and returns its snapshot. The job creates the instance and installs the server files. Progress arrives as the usual `install_job` app events.
2. **Accept the EULA.** The server refuses to start until `eula.txt` contains `eula=true`. `local_server_accept_eula` writes it; `local_server_start` fails with `local_server_eula_not_accepted` until then.
3. **Start.** `local_server_start` runs the pre-launch hook, spawns Java in the instance folder and returns status `starting`. The status changes to `running` when the server prints its `Done (…)! For help` line.
4. **Console.** Output goes to `logs/launcher_log.txt` and the instance's live log, like client output. `local_server_send_command` writes one line to the server's input. If the server does not read its input within 5 seconds, its input is closed and later commands fail with `launcher_error`.
5. **Stop.** `local_server_stop` sends `stop` and waits up to 30 seconds, then kills the process. `local_server_kill` kills it right away. When the process exits, the status becomes `stopped` (stop requested or exit code 0) or `crashed`, and the post-exit hook runs.

```text
starting ──Done line──▶ running ──stop/kill──▶ stopping ──exit──▶ stopped
    │                      │                                     ▲
    └──────────────────────┴──────────exits on its own───────▶ crashed
```

A server counts as running for every place that checks for running instances, for example while deleting or repairing it.

### Forge and NeoForge installer

The installer is resolved from the loader profile in launcher-meta, which names the exact release (for example `net.minecraftforge:forge:1.20.1-47.4.29`). Only Forge and NeoForge's own artifacts are accepted, and the version may only contain letters, digits, `.`, `-`, `_` and `+`.

1. The installer is downloaded from the official maven and checked against the `.sha1` file the maven publishes next to it. It is cached in `meta/libraries/<maven path>/…-installer.jar`.
2. It runs as `java -jar <installer> --installServer <server folder>` with the Java version the game needs. The install job shows the `running_loader_processors` phase.
3. The complete installer output goes to `logs/server-installer.log` in the server folder. The console only shows `installing forge server...` and either `forge server installed.` or `forge server install failed: …` followed by the last 50 lines of output.
4. The installer is killed after 20 minutes, and right away when the install job is cancelled; the job then ends as cancelled.

Repairing the instance runs the installer again. The installer also leaves its own `<installer>.jar.log` in the server folder.

Installed servers start with:

```text
# Minecraft 1.17 and newer
java @user_jvm_args.txt -Xmx<memory>M <JVM args> @libraries/<maven path>/unix_args.txt nogui
#   (win_args.txt on Windows)

# Older Forge releases
java -Xmx<memory>M <JVM args> -jar forge-<version>[-universal].jar nogui
```

`@user_jvm_args.txt` comes first, so the memory and JVM arguments set in the app override it.

### Java, memory and hooks

Local servers use the instance's Java and memory settings, with the global settings as fallback, the same way client instances do:

| Setting                           | Applies to local servers                                                          |
| --------------------------------- | --------------------------------------------------------------------------------- |
| Java installation                 | Yes; the instance override if it is a working Java, otherwise the global one for the version |
| Memory                            | Yes, as `-Xmx`                                                                    |
| JVM arguments                     | Yes, checked as described below                                                   |
| Environment variables             | Yes                                                                               |
| Pre-launch hook                   | Yes; runs in the server folder and is waited on; a non-zero exit stops the start  |
| Wrapper hook                      | Yes; the Java command is appended to it                                           |
| Post-exit hook                    | Yes; runs after the server stops or crashes, without waiting                      |
| Fullscreen, window size, sandbox  | No (client only)                                                                  |

Hooks receive the same variables as client hooks (instance name, id, folder, Java path and Java arguments). On Java 17 and newer `-XX:-UseBASE64Intrinsics` is added, as for clients.

JVM arguments that conflict with how the launcher starts the server are rejected when the server starts, with `launcher_error` naming the argument:

```text
-cp  -classpath  --class-path  -jar  -p  --module-path  --upgrade-module-path
-m  --module  -Dfabric.gameJarPath  and any @argument-file
```

Forms with `=` or `:` (for example `--class-path=libs/*`) are rejected too. `-Xmx` and other tuning flags are allowed. Put Forge-specific flags in `user_jvm_args.txt` instead of an `@` file.

### server.properties

`local_server_get_properties` returns `{ exists, properties: [{ key, value }] }`. When the file does not exist yet, `exists` is `false` and the properties are Minecraft's defaults for the common keys.

`local_server_set_properties` replaces the whole set:

- Changed values are rewritten in place; comments, blank lines, unknown keys and untouched lines are kept as they are.
- Keys left out are removed; new keys are appended in the given order.
- If a key appears more than once, only its last occurrence takes effect (as in Java). Reads report that one, and writes only rewrite that one.
- Saving unchanged properties does not touch the file.
- The result includes `restart_required`, which is `true` when the file changed while the server is running.

Values are validated before anything is written; an invalid value fails with `invalid_server_property`:

| Keys                                                        | Accepted values                                   |
| ----------------------------------------------------------- | ------------------------------------------------- |
| `server-port`, `query.port`, `rcon.port`                    | 1–65535                                           |
| `pvp`, `online-mode`, `white-list`, … (27 boolean keys)     | `true` or `false`                                 |
| `difficulty`                                                | `peaceful`, `easy`, `normal`, `hard` or `0`–`3`   |
| `gamemode`                                                  | `survival`, `creative`, `adventure`, `spectator` or `0`–`3` |
| `max-players`, `spawn-protection`                           | 0–2147483647                                      |
| `view-distance`, `simulation-distance`                      | 2–32                                              |
| `max-world-size`                                            | 1–29999984                                        |
| `server-ip`                                                 | empty or an IP address                            |
| `level-name`                                                | a folder inside the server folder                 |
| anything else                                               | any single-line value                             |

`eula.txt` and `server.properties` are read without following links and are limited to 1 MiB (`local_server_file_too_large`).

### Duplicating a client instance as a server

`local_server_duplicate_from_instance` creates a server with the source's game version and loader and copies:

- **Mods.** Mods whose Modrinth project has `server_side: "unsupported"` are installed **disabled** and listed in `disabled_client_only`. Mods already disabled in the source stay disabled and are not listed. Mods without Modrinth metadata stay enabled and are listed in `unknown_metadata`.
- **Data packs.** Copied into `<level-name>/datapacks/` of the server (`world` by default) as plain files.
- **`config/`.** Copied as is.

Resource packs, shader packs, screenshots, saves, options and other client files are not copied (`skipped_content`, `skipped_categories`). A local server cannot be used as the source (`not_supported_for_local_server`).

### Modpacks on a local server

Installing a modpack into a local server uses the server side of the pack:

- Every file is installed. Files with `env.server: "unsupported"` are installed **disabled**.
- `overrides/` and `server-overrides/` are applied; `client-overrides/` is skipped.
- Pack `options.txt` and `servers.dat` are not captured.

The disabled files are listed in the install job's `disabled_client_only` once the job has finished, so the UI can offer to keep them disabled or enable them again:

```ts
// InstallJobSnapshot (install_job event or install job commands)
job.disabled_client_only // [{ path: "mods/zoom.jar", project_id: "AAAA", name: "Zoom" }]
```

Re-enable them with `local_server_enable_content` (several at once) or the existing `instance_toggle_disable_project`.

Client instances install modpacks exactly as before.

### Shared instances

Local servers cannot be published, relinked or attached as shared instances. Those commands fail with `not_supported_for_local_server`.

### Server icon

The icon in the multiplayer server list is `server-icon.png` in the server folder. Minecraft only shows it if it is a 64x64 PNG, and it reads the file when the server starts, so a new icon appears after the next restart.

- `local_server_get_icon` returns the icon as a `data:image/png;base64,…` URL, or `null` if the server has none. The file is read without following links and is limited to 1 MiB (`local_server_file_too_large`).
- `local_server_set_icon` converts the picked image at `path` into the icon. It accepts PNG, JPEG, WebP, GIF and ICO files up to 10 MiB, with at most 8192 px per side. The image is cropped to a centered square, scaled to 64x64 and written as PNG, replacing any existing icon. The command returns the new icon as a data URL. An image that is too large or can't be decoded fails with `invalid_image`. The app decodes at most two images at once.
- `local_server_remove_icon` deletes the icon. Removing an icon that doesn't exist succeeds.

```ts
const icon = await invoke('plugin:local-server|local_server_set_icon', {
	instanceId,
	path: '/home/me/Pictures/logo.webp',
})
// icon === 'data:image/png;base64,iVBORw0KGgo…'
```

### Access lists

The whitelist, the operators and the bans are the server's own files: `whitelist.json`, `ops.json`, `banned-players.json` and `banned-ips.json` in the server folder. A missing or empty file counts as an empty list. `local_server_get_access_lists` returns all four lists:

```ts
// LocalServerAccessLists (snake_case, like the other local-server types)
{
	whitelist: [{ uuid: 'f84c6a79-0a4e-45e0-879b-cd49ebd4c4e2', name: 'Notch' }],
	ops: [{ uuid, name, level: 4, bypasses_player_limit: false }],
	banned_players: [{ uuid, name, created: '2026-12-17 14:03:11 +0100', source: 'Saikinth', expires: 'forever', reason: 'Griefing' }],
	banned_ips: [{ ip: '203.0.113.7', created, source, expires, reason }],
	pending: false,
}
```

`local_server_access_add` and `local_server_access_remove` change one entry and return the lists as they are afterwards. An entry that is already in the list, or already gone, leaves the lists unchanged. Player names are compared without regard to case.

| `kind`           | Add (`entry`)                                                | Remove (`entry`)                |
| ---------------- | ------------------------------------------------------------ | ------------------------------- |
| `whitelist`      | `{ kind, name }`                                             | `{ kind, key: <player name> }`  |
| `ops`            | `{ kind, name, level? }`; `level` 1–4, default 4             | `{ kind, key: <player name> }`  |
| `banned_players` | `{ kind, name, reason? }`                                    | `{ kind, key: <player name> }`  |
| `banned_ips`     | `{ kind, ip, reason? }`                                      | `{ kind, key: <IP address> }`   |

The input is checked before it reaches the console or the files:

- Player names are 1 to 16 ASCII letters, digits or underscores (`invalid_player_name`).
- IP addresses are IPv4 or IPv6 addresses (`invalid_ip`).
- Control characters and line breaks are removed from reasons, and reasons are cut to 256 characters. An empty reason becomes `Banned by an operator.`
- A `level` outside 1–4 is rejected without a specific code (`internal_error`).

How a change is applied depends on whether the server is running:

- **Server running** (status `starting`, `running` or `stopping`). The server keeps the lists in memory and overwrites the files itself, so the change is sent as a vanilla console command. The app then watches the file for up to 3 seconds until the server has saved it. If it hasn't saved by then, the lists are returned from disk with `pending: true`. The change still takes effect once the server saves, so read the lists again later. If the console reports that the server isn't running, the change is applied to the files instead.

  | Change                | Console command        |
  | --------------------- | ---------------------- |
  | Add to whitelist      | `whitelist add <name>` |
  | Remove from whitelist | `whitelist remove <name>` |
  | Add operator          | `op <name>`            |
  | Remove operator       | `deop <name>`          |
  | Ban player            | `ban <name> <reason>`  |
  | Pardon player         | `pardon <name>`        |
  | Ban IP                | `ban-ip <ip> <reason>` |
  | Pardon IP             | `pardon-ip <ip>`       |

  The console can't set an operator level, so `op` grants the server's `op-permission-level` and `level` is ignored. An operator who is already listed keeps their level.

- **Server stopped.** The app edits the file directly. Edits are serialized across the app, and each file is read again right before it is written. Unknown fields in the files are preserved. Added players get the UUID the server would use:
  - With `online-mode=true` (the default), the app looks up the account at `https://api.mojang.com/users/profiles/minecraft/<name>` and stores Mojang's UUID and spelling of the name. The lookup, including retries, may take up to 10 seconds. An unknown name fails with `player_not_found`, and any other failure with `player_lookup_failed`.
  - With `online-mode=false`, the app uses the offline UUID, `UUID.nameUUIDFromBytes("OfflinePlayer:" + name)` (an MD5-based version 3 UUID), without a network request.

  New bans are written with the current local time as `created`, `source: "Saikinth"` and `expires: "forever"`.

Turning the whitelist on or enforcing it are not access-list changes. They are the `white-list` and `enforce-whitelist` properties, set with `local_server_set_properties`.

```ts
let lists = await invoke('plugin:local-server|local_server_access_add', {
	instanceId,
	entry: { kind: 'ops', name: 'Notch', level: 2 },
})

lists = await invoke('plugin:local-server|local_server_access_add', {
	instanceId,
	entry: { kind: 'banned_ips', ip: '203.0.113.7', reason: 'Spam' },
})
if (lists.pending) {
	// running server hasn't saved yet: refresh with local_server_get_access_lists later
}

await invoke('plugin:local-server|local_server_access_remove', {
	instanceId,
	entry: { kind: 'whitelist', key: 'Notch' },
})
```

### Commands

Commands are invoked as `plugin:local-server|<command>`. Arguments use camelCase in `invoke`. Failures reject with `{ message, code }`.

| Command                                | Arguments                                       | Returns                    |
| -------------------------------------- | ----------------------------------------------- | -------------------------- |
| `local_server_create`                  | `request: { name, gameVersion, loader, loaderVersion?, iconPath?, iconConfig? }` | `InstallJobSnapshot` |
| `local_server_duplicate_from_instance` | `sourceInstanceId, name?`                       | `LocalServerDuplicate`     |
| `local_server_start`                   | `instanceId`                                    | `LocalServerStatus`        |
| `local_server_stop`                    | `instanceId`                                    | `LocalServerStatus`        |
| `local_server_kill`                    | `instanceId`                                    | `LocalServerStatus`        |
| `local_server_send_command`            | `instanceId, command`                           | `null`                     |
| `local_server_get_status`              | `instanceId`                                    | `LocalServerStatus`        |
| `local_server_list_statuses`           | –                                               | `LocalServerStatus[]`      |
| `local_server_get_eula`                | `instanceId`                                    | `boolean`                  |
| `local_server_accept_eula`             | `instanceId`                                    | `null`                     |
| `local_server_get_properties`          | `instanceId`                                    | `ServerProperties`         |
| `local_server_set_properties`          | `instanceId, properties: { key, value }[]`      | `ServerPropertiesWrite`    |
| `local_server_enable_content`          | `instanceId, paths: string[]` (max 4096)        | `string[]` (new paths)     |
| `local_server_get_icon`                | `instanceId`                                    | `string \| null` (data URL) |
| `local_server_set_icon`                | `instanceId, path`                              | `string` (data URL)        |
| `local_server_remove_icon`             | `instanceId`                                    | `null`                     |
| `local_server_get_access_lists`        | `instanceId`                                    | `LocalServerAccessLists`   |
| `local_server_access_add`              | `instanceId, entry: { kind, name?, ip?, level?, reason? }` | `LocalServerAccessLists` |
| `local_server_access_remove`           | `instanceId, entry: { kind, key }`              | `LocalServerAccessLists`   |

`LocalServerDuplicate` is `{ job, included_content, disabled_client_only, unknown_metadata, skipped_content, copied_folders, skipped_categories }`.

`LocalServerAccessLists` is `{ whitelist, ops, banned_players, banned_ips, pending }` (see [Access lists](#access-lists)).

Error codes specific to local servers:

| Code                               | When                                                                 |
| ---------------------------------- | -------------------------------------------------------------------- |
| `not_local_server`                 | A local-server command was called with a client instance             |
| `not_supported_for_local_server`   | Sharing or duplicating a local server                                |
| `local_server_unsupported_loader`  | Creating or starting a Quilt server                                  |
| `local_server_eula_not_accepted`   | Starting before the EULA was accepted                                |
| `local_server_already_running`     | Starting a server that is running                                    |
| `local_server_not_running`         | Stopping, killing or sending a command to a stopped server           |
| `local_server_installer_failed`    | The Forge/NeoForge installer failed, timed out or left no server files |
| `local_server_file_too_large`      | `eula.txt`, `server.properties`, `server-icon.png` or an access-list file is larger than 1 MiB |
| `invalid_server_property`          | A property value was rejected                                        |
| `invalid_image`                    | The picked icon image is too large or can't be read                  |
| `invalid_player_name`              | A player name isn't 1–16 letters, digits or underscores              |
| `invalid_ip`                       | An IP address can't be parsed                                        |
| `player_not_found`                 | Mojang knows no account with that name (online mode)                 |
| `player_lookup_failed`             | The Mojang lookup failed or timed out                                |
| `launcher_error`                   | Rejected JVM argument, hook failure, missing server files or Java    |

Example:

```ts
import { invoke } from '@tauri-apps/api/core'

const job = await invoke('plugin:local-server|local_server_create', {
	request: { name: 'Survival', gameVersion: '1.21.1', loader: 'fabric', loaderVersion: null },
})

// once the install job has succeeded
await invoke('plugin:local-server|local_server_accept_eula', { instanceId: job.instance_id })
try {
	await invoke('plugin:local-server|local_server_start', { instanceId: job.instance_id })
} catch (error) {
	if (error.code === 'launcher_error') console.error(error.message)
}
await invoke('plugin:local-server|local_server_send_command', {
	instanceId: job.instance_id,
	command: 'say hello',
})
```

### Status event

Every status change is sent as the `local_server` app event:

```ts
// AppEvent
{ type: 'local_server', payload: { instance_id: string, state: 'starting' | 'running' | 'stopping' | 'stopped' | 'crashed', exit_code: number | null } }
```

Statuses are kept in memory. After an app restart every server reports `stopped` until it is started again.

### Known limitations

- Servers are not stopped when the app exits; a running server keeps running without the app.
- The server process is not sandboxed. It inherits the app's environment plus the configured variables.
- The port is not checked before starting; a port that is in use makes the server fail on its own.
- The pre-launch hook has no time limit, as for client instances.
- Data packs copied when duplicating are plain files in the world folder; they don't show up in the Content tab.

## Modpack layers

An instance can contain several modpacks. Each one is a **layer**. Layers have positions starting at 0, and lists show the lowest position first. Layers work on client instances and on local servers.

- **Layer 0** mirrors the instance's modpack link (`InstanceLink::ModrinthModpack` / `ImportedModpack`), and both are written in the same transaction. Only layer 0 sets the instance's name and icon and provides the base `servers.dat` and `options.txt`. Layers above it never rename the instance or change its icon.
- **Layers above 0** add their files to the instance. Their `servers.dat` entries are merged into the instance's server list by address.
- A layer comes from a Modrinth version (`modrinth`), from a local modpack revision kept by the app (`local`, see [Local modpacks](#local-modpacks)), or from a `.mrpack` file (`file`).

Layers are stored in SQLite (migration `20261217120000_instance-modpack-layers.sql`):

| Table                                 | Contents                                                              |
| ------------------------------------- | --------------------------------------------------------------------- |
| `instance_modpack_layers`             | One row per layer: source, position, version, follow flag, sync status |
| `instance_modpack_layer_files`        | The files each layer's pack declares, with hashes                     |
| `instance_modpack_resolutions`        | The version picked for a project that several layers declare          |
| `local_modpacks`, `local_modpack_revisions` | Published local modpacks and their numbered revisions           |

The migration added every existing modpack link as layer 0. A pack imported before this change has an incomplete list of declared files (its overrides are unknown), and a background task reads them from the pack later (at most 4 layers every 10 minutes).

The backend lives in `packages/app-lib/src/api/instance/`:

| Path                                | Responsibility                                                           |
| ----------------------------------- | ------------------------------------------------------------------------ |
| `modpack_layers/mod.rs`             | Public API: list, content, plan/import, remove; stored plans             |
| `modpack_layers/plan.rs`            | The diff between layers: files to add, replace or remove, conflicts      |
| `modpack_layers/resolve.rs`         | Picking one Modrinth version for a project several layers declare        |
| `modpack_layers/apply.rs`           | Applying a plan inside an install job                                    |
| `modpack_layers/update.rs`          | Update checks, update plans, follow setting                              |
| `modpack_layers/declarations.rs`    | Reading the declared files of layers imported before layers existed      |
| `modpack_layers/membership.rs`      | Which layer an installed file belongs to, and its provenance             |
| `modpack_layers/storage.rs`         | SQLite rows and queries                                                  |
| `local_modpacks/mod.rs`, `storage.rs` | Publishing, listing, exporting and deleting local modpacks and revisions |
| `export_mrpack.rs`                  | The `.mrpack` builder shared by Export and publishing                    |

The Tauri commands are in `apps/app/src/api/instance.rs` (plugin `instance`).

### Instances with one modpack

As long as an instance has no layer above position 0, installing, updating and repairing its modpack works exactly as before: the existing install path replaces the pack's files. The layer engine, which installs a pack without touching other layers' files, only takes over once a second layer exists. Layer 0 updates then still run as the instance's normal pack update (`install_pack_to_existing_instance` job), but the diff leaves the other layers' files alone.

Importing a Modrinth or file pack into an instance with no modpack and no layers makes that pack layer 0 and links the instance to it. A local modpack never becomes layer 0. It is always added at position 1 or above, so it never renames the instance.

### Where layers are not allowed

Layer commands fail with `modpack_layer_not_allowed` for instances whose content belongs to another source: server-project instances, server-project modpacks, Modrinth Hosting instances, and members of a shared instance. Owners of a shared instance can add layers. Quarantined instances are refused with `internal_error`.

### Plan, then apply

Importing and updating are done in two steps, so that the user can review the result before any file changes:

1. **Plan.** `instance_modpack_layer_plan_import` (or `instance_modpack_layer_plan_update`) reads the pack, computes what would change and returns a `PackLayerPlan`. Nothing on disk changes yet.
2. **Apply.** `instance_modpack_layer_import` (or `instance_modpack_layer_update`) takes the `planId` and the user's conflict choices and starts an install job. Progress arrives as the usual `install_job` app events.

```ts
// PackLayerPlan (camelCase)
{
	planId: '5b7d…',
	add: 12,          // files installed fresh
	replace: 3,       // installed files replaced by another version
	remove: 1,        // installed files removed
	autoResolved: [{ projectId: 'P7dR8mSH', versionId: 'Xb3k…' }],
	conflicts: [
		{
			projectId: 'AANobbMI',            // null for a path conflict
			path: 'mods/sodium.jar',
			title: 'Sodium',
			options: [{ layerId: 'modpack-layer:…', versionId: 'aB1…', versionNumber: '0.6.0', sha1: '…' }],
		},
	],
	incompatible: null, // or { reason: 'game_version' | 'loader', expected: '1.21.1', found: '1.20.1' }
}
```

Plans are kept in memory for **15 minutes** and can be applied once. Applying an unknown, used or expired plan, a plan for another instance or another layer, or a plan whose instance changed since the review fails with `modpack_plan_expired`. Before writing anything, the job checks that the instance still matches the plan: the instance's state, the SHA-512 of the reviewed pack archive, and the hash of every file the plan touches. Plan again and let the user review the new plan.

A plan with `incompatible` set can't be applied (`modpack_layer_incompatible`). A pack is incompatible when it needs a different Minecraft version or mod loader than the instance (a pack without a loader fits every instance, and a Fabric pack also fits a Quilt instance). If only the loader version differs, the higher version is used.

Planning and applying an update are refused while the instance is running. Import and remove jobs are refused by the install job's instance lock, as for any other install.

### Conflicts

When two layers declare the same file differently, the plan handles it in one of these ways:

- **Same Modrinth project, different versions.** The app picks the newest Modrinth version that fits the instance's game version, loader and update channel and any exact pins from other layers. Those picks are listed in `autoResolved`. The decision is stored in `instance_modpack_resolutions`, and the file then shows provenance `resolved`. If no version fits, the conflict goes to the user with one option per layer (`projectId` set). The choice is `{ projectId, path, versionId }`.
- **Same path, not a Modrinth project.** The layer imported first keeps the file. The other layer's version is listed as a conflict (`projectId: null`), and the user can pick a layer instead with `{ path, layerId }`. A path conflict without a choice keeps the default.
- **`servers.dat`.** It is never a conflict. Server lists are merged by address.

On **import**, every project conflict needs a choice, or the command fails with `modpack_layer_conflict_unresolved`. On **update**, a project conflict without a choice keeps the currently installed version, and the layer's `syncStatus` becomes `needs_attention`.

```ts
// ConflictChoice
{ projectId: 'AANobbMI', path: 'mods/sodium.jar', versionId: 'aB1…' } // project conflict
{ projectId: null, path: 'config/foo.toml', layerId: 'modpack-layer:…' } // path conflict
```

### Removing a layer

`instance_modpack_layer_remove` starts a `remove_modpack_layer` job:

- `keepFiles: true` (**Detach**) removes the layer but keeps its files as the instance's own content.
- `keepFiles: false` (**Remove**) deletes the files that no other layer declares, except files the user has changed. Files that another layer also declares switch to that layer's version. If no single version fits a project that the remaining layers still declare differently, the installed version stays and those layers get `needs_attention`.

Removing layer 0 unlinks the instance from its modpack. The other layers keep their positions, and servers merged from the removed layer stay in `servers.dat`.

### Following updates

Layers from Modrinth and from local modpacks can follow updates (`followUpdates`, on by default, also for layers created by the migration). The app checks followed layers when it starts, every 10 minutes, and when the content list is refreshed by hand. At most 4 layers are checked at once, and each check may take up to 30 seconds. When a check finds a newer version, the layer gets `syncStatus: "update_available"` and `latestAvailable`: a Modrinth version id, or a local revision number as a string. Publishing a new local revision marks its followers right away. Updates are never applied automatically:

1. `instance_modpack_layer_plan_update(instanceId, layerId, target?)` plans the update to `target`, by default `latestAvailable`.
2. `instance_modpack_layer_update(instanceId, layerId, planId, choices)` applies it as an `update_modpack_layer` job. For layer 0 of a Modrinth pack, it runs the instance's normal pack update instead (`install_pack_to_existing_instance` job).

`instance_modpack_layer_set_follow` turns checks on or off. Turning them on checks the instance right away. File layers can't be followed. A pack imported from a file before layers existed stays a file layer. To follow it, import it again as a Modrinth or local layer.

Layer changes found by checks or made by `set_follow` are sent as the `instance` app event with `edited`. There is no separate layer event.

`syncStatus` is `up_to_date`, `update_available` or `needs_attention`. The values `pending`, `applying` and `error` exist in the schema but are not set yet.

### Content and provenance

`instance_modpack_layer_content` returns the installed files a layer accounts for, as the usual `ContentItem`s. Each item has a `provenance`:

| `provenance` | Meaning                                                                                  |
| ------------ | ---------------------------------------------------------------------------------------- |
| `pack`       | The file is exactly what the layer declares                                              |
| `resolved`   | The file is the version picked for a project several layers declare                      |
| `override`   | The file differs from what the layer declares (shown as "Modified"; can be bulk-updated) |

Files that no layer declares have no `provenance` and appear in the instance's regular content list.

### Local modpacks

A local modpack is a pack published from an instance and kept by the app, so that other instances can import it as a layer and follow it. Each publish adds a numbered **revision** (1, 2, …). Revision numbers are never reused, even after a revision is deleted: the pack keeps a `next_revision` counter, and archives are recognized by pack id, revision and hash.

- `local_modpack_publish` exports the instance with the same file selection as Export (`included` / `excluded` export candidate paths). The `.mrpack` is stored in the app's content store and kept for as long as the revision exists. The command returns `{ id, revision }`.
  - Without `localModpackId`, it creates a new pack. With it, it publishes the next revision of that pack.
  - New revisions can only be published from the source instance, or from any instance once the source instance has been deleted.
  - If another revision was published in the meantime, the command fails and asks to publish again.
  - Followers on an older revision are marked `update_available`.
  - A pack published from a local server marks its enabled files as required on servers (`env.server: "required"`).
  - The `included` / `excluded` selection is saved on the pack. `local_modpack_last_selection` returns it as `{ included, excluded }`, or `null` for packs published before it was kept, so the next publish can start from it.
- `local_modpack_list` lists every local modpack with its latest revision's game version and loader: `{ id, name, latestRevision, sourceInstanceId, gameVersion, loader }[]`.
- `local_modpack_export_file` copies a stored revision, the latest by default, to a `.mrpack` file. The copy is a one-off: importing it later gives a followable layer only if the file is byte-identical to the stored revision (see below).
- `local_modpack_revisions` lists a pack's revisions, newest first: `{ revision, versionNumber, created, gameVersion, loader, loaderVersion, usedBy: { instanceId, instanceName, layerId }[] }[]`. `created` is an RFC 3339 timestamp. `usedBy` lists the layers applied from that revision, so the UI can show what a deletion removes.

A local modpack can't be imported into its source instance (`modpack_layer_self_import`), and it can't be imported twice into the same instance.

#### Deleting revisions and packs

An imported layer keeps reading its revision's archive (to restore overrides and resolve other layers' removals), so a revision can't go while a layer still uses it. Deleting cascades instead:

- `local_modpack_delete_revision(localModpackId, revision)` deletes one revision.
- `local_modpack_delete(localModpackId)` deletes the pack with every revision.

Both commands do the following, in order:

1. If any instance with a layer on what is deleted is running, they fail with `local_modpack_in_use_running` before anything changes. The message names the running instances.
2. They remove every such layer with **Remove** semantics (`keepFiles: false`). Each removal is a normal `remove_modpack_layer` install job, so it shows up in the install jobs UI. The command waits for each job to end: one instance's layers one after another, different instances side by side.
3. Only when every removal succeeded do they delete the revision rows and release their archives from the content store, in one transaction. The archives themselves are deleted later by the store's cleanup.

If a removal fails, its job rolls the instance back and the command fails after the other removals finish. The revision and its archive stay, so no layer is ever left pointing at a missing archive. Layers already removed stay removed. If a layer started using the revision while the removals ran, the command fails and asks to delete again.

The commands resolve with `null` once everything is done. They don't return the removal jobs.

Deleting the newest revision makes the highest remaining revision the latest (`latestRevision` in `local_modpack_list`). Followed layers of the pack are checked against it again: a layer on that revision becomes `up_to_date`, older ones get `update_available` with the new `latestAvailable`. Layers in `needs_attention` keep their status. Changed instances get the `instance` app event with `edited`. Deleting the only remaining revision deletes the whole pack, which then disappears from `local_modpack_list`.

#### `saikinth-pack.json`

Every published archive contains a `saikinth-pack.json` at its root, next to `modrinth.index.json`. The file names the pack, the revision and the layers of the instance it was published from:

```json
{
	"id": "3f0c9a52-6f1e-4d0b-9a77-0f6c2b8e1d44",
	"revision": 2,
	"name": "Friends SMP",
	"layers": [
		{
			"sourceType": "modrinth",
			"name": "Fabulously Optimized",
			"projectId": "1KVo5zza",
			"versionId": "Wd8hT2xQ",
			"versionNumber": "6.4.0",
			"localModpackId": null,
			"revision": null
		}
	]
}
```

When a `.mrpack` file is imported, the app reads this file (at most 64 KiB). The import becomes a followable `local` layer only if the archive's SHA-512 matches the stored archive of the revision named in the file. Any other archive becomes a plain `file` layer, including edited copies, packs from other apps, and archives with an unreadable or oversized manifest. `layers` is informational, and a missing `layers` reads as an empty list.

### Commands

Commands are invoked as `plugin:instance|<command>`. Arguments use camelCase in `invoke`, and the returned layer types are camelCase too. Failures reject with `{ message, code }`.

| Command                               | Arguments                                                                 | Returns                 |
| ------------------------------------- | ------------------------------------------------------------------------- | ----------------------- |
| `instance_modpack_layers_list`        | `instanceId`                                                              | `PackLayer[]`           |
| `instance_modpack_layer_content`      | `instanceId, layerId, cacheBehaviour?`                                    | `ContentItem[]`         |
| `instance_modpack_layer_plan_import`  | `instanceId, source: PackLayerSource`                                     | `PackLayerPlan`         |
| `instance_modpack_layer_import`       | `instanceId, planId, choices: ConflictChoice[]`                           | `InstallJobSnapshot`    |
| `instance_modpack_layer_remove`       | `instanceId, layerId, keepFiles: boolean`                                 | `InstallJobSnapshot`    |
| `instance_modpack_layer_plan_update`  | `instanceId, layerId, target?: string` (version id or revision number)    | `PackLayerPlan`         |
| `instance_modpack_layer_update`       | `instanceId, layerId, planId, choices: ConflictChoice[]`                  | `InstallJobSnapshot`    |
| `instance_modpack_layer_set_follow`   | `instanceId, layerId, follow: boolean`                                    | `null`                  |
| `local_modpack_publish`               | `instanceId, localModpackId?, name, versionNumber, included: string[], excluded: string[]` | `{ id, revision }` |
| `local_modpack_list`                  | –                                                                         | `LocalModpackSummary[]` |
| `local_modpack_export_file`           | `localModpackId, revision?: number, exportPath`                           | `null`                  |
| `local_modpack_revisions`             | `localModpackId`                                                          | `LocalModpackRevisionSummary[]` |
| `local_modpack_delete_revision`       | `localModpackId, revision: number`                                        | `null` (after the removals) |
| `local_modpack_delete`                | `localModpackId`                                                          | `null` (after the removals) |
| `local_modpack_last_selection`        | `localModpackId`                                                          | `{ included: string[], excluded: string[] } \| null` |

```ts
// PackLayerSource
{ type: 'modrinth', projectId: '1KVo5zza', versionId: 'Wd8hT2xQ' }
{ type: 'local', localModpackId: '3f0c9a52-…', revision: 2 } // revision optional, latest by default
{ type: 'file', path: '/home/me/Downloads/pack.mrpack' }

// PackLayer
{
	id: 'modpack-layer:…', position: 1, sourceType: 'modrinth' | 'local' | 'file',
	name, versionNumber, projectId, versionId, localModpackId, revision,
	followUpdates: true, syncStatus: 'up_to_date', latestAvailable: null,
	iconUrl, counts: { mod: 42, resourcepack: 2 }, overrideCount: 1,
}
```

Install jobs started by these commands have these `kind` values (`InstallJobKind`):

| `kind`                 | Started by                                                   |
| ---------------------- | ------------------------------------------------------------ |
| `import_modpack_layer` | `instance_modpack_layer_import`                              |
| `remove_modpack_layer` | `instance_modpack_layer_remove`, `local_modpack_delete_revision`, `local_modpack_delete` |
| `update_modpack_layer` | `instance_modpack_layer_update` (layers above 0)             |

Error codes specific to modpack layers:

| Code                                 | When                                                                          |
| ------------------------------------ | ----------------------------------------------------------------------------- |
| `modpack_layer_not_allowed`          | The instance's content belongs to another source, or a shared-instance member |
| `modpack_layer_incompatible`         | Applying a plan whose pack needs another game version or loader               |
| `modpack_layer_conflict_unresolved`  | Importing without a choice for every project conflict                         |
| `modpack_layer_self_import`          | Importing a local modpack into the instance it was published from             |
| `modpack_plan_expired`               | The plan is unknown, used, older than 15 minutes, or the instance changed     |
| `local_modpack_in_use_running`       | Deleting a local modpack or revision while an instance using it is running    |

The following failures don't have a specific code and reach the UI as `internal_error`: an unknown instance, layer, local modpack or revision, a pack that is already applied, planning or applying an update while the instance runs, following a file layer, publishing a new revision from another instance, publishing while another revision was published, and a layer starting to use a revision while it was being deleted. A layer removal that fails during a deletion reaches the UI with the removal job's error.

Example: import a Modrinth pack as a second layer, then publish the instance as a local modpack.

```ts
import { invoke } from '@tauri-apps/api/core'

const plan = await invoke('plugin:instance|instance_modpack_layer_plan_import', {
	instanceId,
	source: { type: 'modrinth', projectId: '1KVo5zza', versionId: 'Wd8hT2xQ' },
})
if (plan.incompatible) throw new Error(`needs ${plan.incompatible.reason} ${plan.incompatible.found}`)

const choices = plan.conflicts.map((conflict) =>
	conflict.projectId
		? { projectId: conflict.projectId, path: conflict.path, versionId: conflict.options[0].versionId }
		: { projectId: null, path: conflict.path, layerId: conflict.options[0].layerId },
)

try {
	const job = await invoke('plugin:instance|instance_modpack_layer_import', {
		instanceId,
		planId: plan.planId,
		choices,
	})
	// job.kind === 'import_modpack_layer'; follow it through install_job events
} catch (error) {
	if (error.code === 'modpack_plan_expired') {
		// plan again and let the user review the new plan
	}
}

const published = await invoke('plugin:instance|local_modpack_publish', {
	instanceId,
	localModpackId: null,
	name: 'Friends SMP',
	versionNumber: '1.0.0',
	included: ['mods', 'config'],
	excluded: [],
})
// { id: '3f0c9a52-…', revision: 1 }
```
