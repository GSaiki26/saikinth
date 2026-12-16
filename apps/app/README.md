# Saikinth

Saikinth is a fork of the [Modrinth App](https://modrinth.com/app), a desktop application for managing your Minecraft mods. It is built with [Tauri](https://tauri.app/) and [Vue](https://vuejs.org/). It still uses the Modrinth platform for browsing and installing content, but it is not made, endorsed or supported by Rinth, Inc.

<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, duplicate-as-server and server-side modpack installs, Servers tab UI)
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

`LocalServerDuplicate` is `{ job, included_content, disabled_client_only, unknown_metadata, skipped_content, copied_folders, skipped_categories }`.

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
| `local_server_file_too_large`      | `eula.txt` or `server.properties` is larger than 1 MiB               |
| `invalid_server_property`          | A property value was rejected                                        |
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
