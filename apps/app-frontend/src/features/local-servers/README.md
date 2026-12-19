# Local servers

Frontend for local Minecraft server instances: dedicated vanilla, Fabric, Forge and NeoForge servers that the app installs, runs and manages on this machine. A local server is an instance with `kind: 'local_server'`. It is listed on the Servers tab, never in the Library, and it is never launched through `instance_run`.

> [!NOTE]
> A local server is not a "server instance". `isServerInstance` already means a client instance linked to a remote server project. Use `isLocalServer` for this feature.

<!-- prettier-ignore-start -->
<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, server icon and whitelist/operator/ban management, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Modpack layers (e.g. multiple modpacks per instance with version-conflict resolution, followable local modpacks with revisions, per-pack updates)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->
<!-- prettier-ignore-end -->

The Tauri commands, their arguments and error codes are documented in [the app README](../../../../app/README.md#local-servers). This README covers the frontend side only.

## Module map

| Module                                                             | Layer    | Responsibility                                                                                                                           |
| ------------------------------------------------------------------ | -------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `platform/app-lib/local-servers/commands.ts`                       | platform | One `invoke('plugin:local-server\|…')` wrapper per command. No Vue, no queries.                                                          |
| `platform/app-lib/local-servers/types.ts`                          | platform | Request and response types, including the access-list types; re-exports the generated event types.                                       |
| `platform/dialogs.ts`                                              | platform | `pickImageFile(name, extensions)` for the server icon; resolves `null` on cancel.                                                        |
| `features/local-servers/local-server.ts`                           | feature  | `isLocalServer`, loaders, EULA URL, error codes, `SERVER_ICON_EXTENSIONS`, `OPERATOR_LEVELS`, `isValidPlayerName`, `getAppLibErrorCode`. |
| `features/local-servers/queries.ts`                                | feature  | `localServerKeys` and query options for status, `server.properties`, icon and access lists.                                              |
| `features/local-servers/use-save-local-server-properties.ts`       | feature  | Shared `server.properties` save mutation used by the Server properties and Players tabs.                                                 |
| `features/local-servers/use-local-server-status.ts`                | feature  | `useLocalServerStatus(id, enabled)`: `state`, `exitCode`, `active`.                                                                      |
| `features/local-servers/actions-context.ts`                        | feature  | Root provider: start, stop, kill, restart, create, duplicate, plus status events.                                                        |
| `features/local-servers/local-server-modals.vue`                   | feature  | Creation flow, EULA, duplicate and disabled-content modals; `install_job` listener.                                                      |
| `features/local-servers/local-servers-section.vue`                 | feature  | Servers tab list, reusing `LibrarySection` in the `local-servers` scope.                                                                 |
| `features/local-servers/pages/servers-page.vue`                    | feature  | Servers route: local servers above the unchanged Hosting page.                                                                           |
| `features/instances/settings-modal/server-properties-settings.vue` | feature  | `server-properties` settings tab. Mounts the server icon section first.                                                                  |
| `features/instances/settings-modal/server-icon-section.vue`        | feature  | Server icon preview, Upload and Remove.                                                                                                  |
| `features/instances/settings-modal/players-settings.vue`           | feature  | `players` settings tab: whitelist toggles and the four access lists.                                                                     |
| `providers/setup/app-event-codec.ts`                               | provider | Normalizes the `local_server` event and `install_job.disabled_client_only`.                                                              |

Platform code must not import from `features/`. Where platform code needs the check, it compares `instance.kind === 'local_server'` inline, as in `platform/adapters/browse/browse-page.vue`.

## Calling the platform wrappers

Call the wrappers directly only for one-off reads. Process control goes through the actions context, so EULA handling and status updates stay in one place.

```ts
import { getAppLibErrorCode, LOCAL_SERVER_ERROR_CODES } from '@/features/local-servers/local-server'
import { getLocalServerProperties, sendLocalServerCommand } from '@/platform/app-lib/local-servers/commands'

const { exists, properties } = await getLocalServerProperties(instanceId)

try {
	await sendLocalServerCommand(instanceId, 'say hello')
} catch (error) {
	if (getAppLibErrorCode(error) === LOCAL_SERVER_ERROR_CODES.notRunning) {
		// The server stopped in the meantime.
	}
}
```

Errors are `{ message, code }`. Unknown codes show their `message`.

### Error codes

`LOCAL_SERVER_ERROR_CODES` lists the codes the frontend branches on:

| Key                     | Code                             | Where it is handled                                            |
| ----------------------- | -------------------------------- | -------------------------------------------------------------- |
| `eulaNotAccepted`       | `local_server_eula_not_accepted` | `start` prompts for the EULA once more                         |
| `notRunning`            | `local_server_not_running`       | Stop and kill treat the server as stopped                      |
| `invalidServerProperty` | `invalid_server_property`        | Server properties tab, next to the field                       |
| `invalidImage`          | `invalid_image`                  | Server icon section, inline under the icon                     |
| `invalidPlayerName`     | `invalid_player_name`            | Players tab, inline under the list it was added to             |
| `invalidIp`             | `invalid_ip`                     | Players tab, banned IPs                                        |
| `playerNotFound`        | `player_not_found`               | Players tab: no Minecraft account uses the name                |
| `playerLookupFailed`    | `player_lookup_failed`           | Players tab: the name lookup failed, for example while offline |

Any other code goes to `handleError(toError(error))` as a toast.

## Status flow

Every status lives in the TanStack Query cache under `localServerKeys.status(instanceId)`.

1. `useLocalServerStatus` fetches `local_server_get_status` on mount (`networkMode: 'always'`). With no data yet, the state is `stopped`.
2. `setupLocalServerActionsProvider` subscribes to `local_server` app events at the root and writes each status into the cache with `setQueryData`. Events are the source of truth.
3. Start, stop and kill also return a status snapshot. The provider keeps a revision counter per instance that every event increments. A command's snapshot is applied only if no event arrived while the command ran, so a late `starting` response never overwrites a newer `crashed` event.

```text
local_server event ──► revision++ ──► setQueryData(status)
command response   ──► revision unchanged? ──► setQueryData(status)
                                       └── changed ──► dropped
```

States are `starting`, `running`, `stopping`, `stopped` and `crashed`. `isLocalServerActive` is true for the first three. `exit_code` is set after a run that exited with one; the instance header shows it as "Crashed (exit code N)".

Local servers emit no `process` events. Console output arrives as `log` events, and the backend clears the log buffer on start.

## Using the actions context

```vue
<script setup lang="ts">
import { computed } from 'vue'

import { injectLocalServerActions } from '@/features/local-servers/actions-context'
import { useLocalServerStatus } from '@/features/local-servers/use-local-server-status'

const props = defineProps<{ instanceId: string }>()

const localServerActions = injectLocalServerActions()
const status = useLocalServerStatus(() => props.instanceId, true)
const starting = computed(() => localServerActions.isStarting(props.instanceId))
</script>

<template>
	<button v-if="!status.active.value" :disabled="starting" @click="localServerActions.start(instanceId)">Start</button>
	<button v-else-if="status.state.value === 'running'" @click="localServerActions.stop(instanceId)">Stop</button>
	<button v-else-if="status.state.value === 'stopping'" @click="localServerActions.kill(instanceId)">Kill</button>
</template>
```

`useInstanceActions` (Library cards, instance menus) already routes play and stop to these actions for local servers, so most components only need `useInstanceActions`.

The provider is set up once in `providers/setup.ts`, and `App.vue` renders `<LocalServerModals ref="localServerModals" />` for it. `create()` opens the creation flow and `duplicateAsServer(instance)` opens the name prompt.

## EULA flow

`start(instanceId)`:

1. Reads `local_server_get_eula`. If the EULA is not accepted, it opens the EULA modal (link to `MINECRAFT_EULA_URL`, Accept and Cancel). Cancel aborts the start.
2. On Accept, calls `local_server_accept_eula`, then `local_server_start`.
3. If start still rejects with `local_server_eula_not_accepted`, for example because `eula.txt` was edited, it prompts once more and retries once.

Repeated start calls for the same instance are ignored while one is in progress, and `isStarting(id)` is true for the whole flow, prompt included.

## Disabled client-only content

When a local-server install job finishes, `install_job.disabled_client_only` lists mods that were installed disabled because their project does not support servers. This happens after duplicating a client instance or installing a modpack. `local-server-modals.vue` then queues a prompt with checkboxes: Keep disabled, Re-enable all, or Re-enable selected (`local_server_enable_content`).

The prompt fires once per job:

- only for `status === 'succeeded'` with a non-empty list;
- job ids already prompted are skipped (kept in memory);
- jobs whose `finished` time is before the current app session started are skipped, so old jobs replayed after a restart never prompt again.

## Settings modal tabs

Tabs are opened by id (`InstanceSettingsTabId`), never by index. Indices shift because tabs are hidden per instance kind.

```ts
import { injectInstanceActions } from '@/features/instances/instance-actions/context'
import { injectInstancePage } from '@/features/instances/instance-context'

injectInstancePage().openSettings('players')

injectInstanceActions().openSettings(instance, 'server-properties')
```

For local servers, `server-properties` and `players` are added (`shown: localServer` in `settings-modal/index.vue`). `window`, `sandbox`, `sharing` and `syncing` are hidden. `java` and `hooks` stay. Installation offers only `LOCAL_SERVER_LOADERS`.

### Server properties tab

The `server-properties` tab:

- starts with the server icon section (see below);
- shows common fields plus an advanced key/value list in file order;
- saves the full ordered list through `useSaveLocalServerProperties`;
- blocks saving while an advanced row has no name or reuses another row's key;
- shows `invalid_server_property` next to the field, or at form level when the key cannot be matched;
- offers Restart when the response has `restart_required`.

### Server icon

`server-icon-section.vue` shows the server's `server-icon.png`, which Minecraft displays in the multiplayer server list.

- **Read:** `getLocalServerIcon(id)` returns a PNG data URL, or `null` when the server has no icon. It is cached under `localServerKeys.icon(id)`.
- **Upload:** `pickImageFile(filterName, SERVER_ICON_EXTENSIONS)` (png, jpg, jpeg, webp, gif, ico), then `setLocalServerIcon(id, path)`. The backend converts the image to a 64×64 PNG and returns its data URL, which is written to the cache with `setQueryData`. `invalid_image` shows inline; other errors toast.
- **Remove:** `removeLocalServerIcon(id)`, then the cache is set to `null`.
- Upload and Remove are disabled while either runs. A running server shows the new icon after a restart, which the section says.

```ts
import { useMutation, useQueryClient } from '@tanstack/vue-query'

import { localServerKeys } from '@/features/local-servers/queries'
import { setLocalServerIcon } from '@/platform/app-lib/local-servers/commands'

const queryClient = useQueryClient()
const setIcon = useMutation({
	mutationFn: ({ instanceId, path }: { instanceId: string; path: string }) => setLocalServerIcon(instanceId, path),
	onSuccess: (dataUrl, { instanceId }) => {
		queryClient.setQueryData(localServerKeys.icon(instanceId), dataUrl)
	},
})
```

### Players tab

`players-settings.vue` is the `players` tab. It is shown only for local servers.

**Whitelist toggles.** "Whitelist" and "Enforce whitelist" are the `white-list` and `enforce-whitelist` keys of `server.properties`. A toggle reads the cached properties, replaces or appends that one key, and saves the whole list with the shared `useSaveLocalServerProperties` mutation. While the save runs, the toggles show the list being saved. When the response has `restart_required` and the server is active, an admonition offers Restart (`localServerActions.restart`).

**Access lists.** Four sections, read with `getLocalServerAccessLists(id)` under `localServerKeys.accessLists(id)` (`staleTime: 0`, so they are re-read every time the tab mounts):

| Section        | `AccessListKind` | Add fields                            | Row key |
| -------------- | ---------------- | ------------------------------------- | ------- |
| Whitelist      | `whitelist`      | player name                           | name    |
| Operators      | `ops`            | player name, level 1 to 4 (default 4) | name    |
| Banned players | `banned_players` | player name, optional reason          | name    |
| Banned IPs     | `banned_ips`     | IP address, optional reason           | IP      |

Adding validates on the client first: player names must match `isValidPlayerName` (1 to 16 letters, digits or underscores), and an IP must not be empty. Then `addLocalServerAccess(id, entry)` runs. Backend codes `invalid_player_name`, `invalid_ip`, `player_not_found` and `player_lookup_failed` show inline under that section; anything else shows its message there. Removing calls `removeLocalServerAccess(id, { kind, key })` and toasts on error. Only one add or remove runs at a time.

```ts
import { isValidPlayerName } from '@/features/local-servers/local-server'
import { addLocalServerAccess } from '@/platform/app-lib/local-servers/commands'

if (isValidPlayerName(name)) {
	const lists = await addLocalServerAccess(instanceId, { kind: 'ops', name, level: 2 })
}
```

**Pending changes.** Both commands return the new `LocalServerAccessLists`, which is written to the cache with `setQueryData`. On a stopped server the backend edits `whitelist.json`, `ops.json`, `banned-players.json` and `banned-ips.json` directly, looking up the player's UUID (an offline UUID when `online-mode=false`). On a running server it sends the matching console command instead and returns `pending: true`, because the server has not saved its files yet. The tab then shows "Applying changes on the running server…" and invalidates the lists once after `PENDING_REFETCH_DELAY_MS` (3 s). The timer is cleared when the tab unmounts.

### Shared properties mutation

Writes normally use `useMutation` in the component that makes them (see [Adding a local-server command](#adding-a-local-server-command)). `use-save-local-server-properties.ts` is the exception: two tabs write the same file, so the cache effect lives in one composable. On success it stores the written list in `localServerKeys.properties(id)`, so the other tab sees it without a refetch. The composable carries only that cache effect; each caller adds its own UI handling through `mutate` options.

```ts
import { useSaveLocalServerProperties } from '@/features/local-servers/use-save-local-server-properties'

const saveProperties = useSaveLocalServerProperties()

saveProperties.mutate(
	{ instanceId, properties },
	{
		onSuccess: (result) => {
			restartRequired.value = result.restart_required
		},
		onError: (error) => handleError(toError(error)),
	},
)
```

Any new tab that edits `server.properties` uses this composable rather than calling `setLocalServerProperties` itself.

## Query keys

| Key                               | Holds                    | Kept fresh by                                                   |
| --------------------------------- | ------------------------ | --------------------------------------------------------------- |
| `localServerKeys.status(id)`      | `LocalServerStatus`      | `local_server` events and command results                       |
| `localServerKeys.properties(id)`  | `ServerProperties`       | `staleTime: 0`; the shared save mutation                        |
| `localServerKeys.icon(id)`        | data URL or `null`       | Upload and Remove results                                       |
| `localServerKeys.accessLists(id)` | `LocalServerAccessLists` | `staleTime: 0`; add/remove results; one refetch after `pending` |

`localServerKeys.all` matches every one of them.

## Browse environment override

When browse targets a local server (`/browse/<type>?i=<id>`):

- The provided filter `environment: server` is locked, with an Unlock button and its own lock message.
- While it is locked, the search sends an app-side `environmentOverride` that includes every environment a server may run: `server_only`, `dedicated_server_only`, `server_only_client_optional`, `client_and_server`, `client_only_server_optional`, `client_or_server`, `client_or_server_prefers_both` and `unknown`. Only `client_only` and `singleplayer_only` are excluded.
- After Unlock, the override is off and the shared environment facets apply as on the website.
- Resource pack and shader tabs are hidden. A direct URL to them redirects to the first visible tab.
- The shared `getEnvironmentFilterGroups` in `packages/ui/src/utils/search.ts` is unchanged, so the website and hosting browse keep their meaning of "Server".

Client instances linked to a remote server keep their locked `environment: client` filter.

## Where local servers are excluded

| Place                                                    | How                                                                         |
| -------------------------------------------------------- | --------------------------------------------------------------------------- |
| Library grid, recent worlds (`pages/Index.vue`)          | `filter(!isLocalServer)`                                                    |
| Quick instance switcher                                  | `filter(!isLocalServer)`                                                    |
| Add server to instance (`AddServerToInstanceModal.vue`)  | `filter(!isLocalServer)`                                                    |
| Server install lookup (`providers/server-install.ts`)    | `findInstalledInstance` skips them                                          |
| Hosting play (`features/hosting/use-server-play.ts`)     | shared-instance lookup skips them                                           |
| Deep-link `LaunchInstance` (`App.vue`)                   | ignored for local servers                                                   |
| Synced options sources (`syncing-settings.vue`)          | `filter(!isLocalServer)`; game-option sources are filtered by the backend   |
| Screenshots page groups                                  | `filter(!isLocalServer)`                                                    |
| Server browse running check (`use-app-server-browse.ts`) | inline `kind` check                                                         |
| Content install targets (`providers/content-install.ts`) | the backend excludes them for resource packs and shaders                    |
| Instance page                                            | worlds, screenshots and share tabs hidden; export modpack hidden            |
| Instance menus                                           | "Duplicate as server" only for clients; shortcut hidden; Play becomes Start |

Modpack layers ("Import modpack…" and "Export to modpack…" in the instance menu) are offered for local servers on purpose. See [the modpack layers README](../instances/modpack-layers/README.md).

To exclude local servers from a new picker that would play, launch or use client features:

```ts
import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { isLocalServer } from '@/features/local-servers/local-server'
import { instanceListQueryOptions } from '@/features/instances/queries'

const instancesQuery = useQuery(instanceListQueryOptions())
const clientInstances = computed(() => (instancesQuery.data.value ?? []).filter((instance) => !isLocalServer(instance)))
```

## Adding a local-server command

1. **Rust:** add the command to `apps/app/src/api/local_server.rs`, register it in the plugin's `invoke_handler` and in `apps/app/build.rs`. Its permission comes from `local-server:default` in `apps/app/capabilities/plugins.json`. See [the app README](../../../../app/README.md#local-servers).
2. **Wrapper:** add a function to `platform/app-lib/local-servers/commands.ts`. Arguments are camelCase in `invoke` and snake_case in Rust; return types go in `types.ts` and mirror what the Rust struct serializes (local-server types are snake_case).

   ```ts
   /** Saves the server's world to disk. */
   export function saveLocalServerWorld(instanceId: string): Promise<null> {
   	return invoke('plugin:local-server|local_server_save_world', { instanceId })
   }
   ```

3. **Query or mutation:** reads get a key in `localServerKeys` and a query-options factory in `queries.ts`. Writes use `useMutation` in the component, then `setQueryData` or `invalidateQueries` on the affected keys. When the command returns the new state (icon, access lists), write it with `setQueryData` instead of refetching. When several components write the same data, put the mutation in a shared `use-*.ts` composable that holds only the cache effect, as `use-save-local-server-properties.ts` does. Commands that change process state belong in the actions context, through `runStatusCommand` so the revision guard applies.
4. **Events:** if the command emits a new or changed app event, regenerate the bindings with `pnpm app:dev` (see `src/generated/app-events/README.md`). Then add or update the case in `decodeAppEvent` (`providers/setup/app-event-codec.ts`): unit enums go through `unitVariant`, and `Option` fields become `nullable`. An unhandled tag throws and drops the event.
5. **Errors:** if the frontend reacts to a new error code, add it to `LOCAL_SERVER_ERROR_CODES` and branch on `getAppLibErrorCode(error)`. Expected codes shown inline go through a code → message map, as `ADD_ERROR_MESSAGES` in `players-settings.vue` does.
6. **i18n:** new strings go through `defineMessages`. `pnpm prepr:frontend:app` extracts them into `src/locales/en-US/index.json`.

## Known gaps

- If the EULA modal is not mounted when start asks for it, the confirm promise never settles and `isStarting` stays true until reload.
- The frontend has no timeout that turns Stop into Kill. The backend stop kills the process after its own timeout, and Kill is offered while stopping.
- Every local-server card and page fetches its own status. `listLocalServerStatuses` exists but is unused.
- A failed status query shows as `stopped`, with no error.
- Running local servers do not appear in the title-bar running list, which reads `process_get_all`.
- A lost or undecodable `local_server` event leaves stale state until the query refetches on remount or focus. Console reset and refresh depend on seeing the state transition.
- `invalid_server_property` placement parses the key from the error message (`invalid value for server property {key}: …`). If that wording changes, the error falls back to form level.
- `server.properties` edits made outside the app while the form has unsaved changes are overwritten on save.
- The whitelist toggles only rewrite `server.properties` and offer a restart. They don't send `whitelist on` or `whitelist off` to a running server.
- If the Server properties tab has unsaved edits, saving it overwrites a toggle change made in the Players tab, because it saves its own full copy of the file.
- Access-list changes race with a server start: the backend can see the server as stopped, start it, and the starting server then overwrites the direct file edit. While the server is stopping, the change goes to the console and may be dropped; the tab shows the pending note, then no change. The lists are re-read only once after a pending change.
- On a running server, ban reasons go through the `ban` and `ban-ip` console commands, which expand `@a` and `@e` selectors in the reason. On a stopped server the reason is stored as typed.
- Rows are keyed by player name. Entries without a valid name, written by other tools, can't be removed from the app.
- An operator level outside 1 to 4 is rejected by the backend as `internal_error`; the tab only offers 1 to 4.
- The disabled-content prompt queue is kept in memory only and is lost on reload.
- Any new client-only picker that forgets the `isLocalServer` filter will offer local servers.
