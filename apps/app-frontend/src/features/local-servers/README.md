# Local servers

Frontend for local Minecraft server instances: dedicated vanilla, Fabric, Forge and NeoForge servers that the app installs, runs and manages on this machine. A local server is an instance with `kind: 'local_server'`. It is listed on the Servers tab, never in the Library, and it is never launched through `instance_run`.

> [!NOTE]
> A local server is not a "server instance". `isServerInstance` already means a client instance linked to a remote server project. Use `isLocalServer` for this feature.

<!-- prettier-ignore-start -->
<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->
<!-- prettier-ignore-end -->

The Tauri commands, their arguments and error codes are documented in [the app README](../../../../app/README.md#local-servers). This README covers the frontend side only.

## Module map

| Module                                                             | Layer    | Responsibility                                                                      |
| ------------------------------------------------------------------ | -------- | ----------------------------------------------------------------------------------- |
| `platform/app-lib/local-servers/commands.ts`                       | platform | One `invoke('plugin:local-server\|…')` wrapper per command. No Vue, no queries.     |
| `platform/app-lib/local-servers/types.ts`                          | platform | Request and response types; re-exports the generated event types.                   |
| `features/local-servers/local-server.ts`                           | feature  | `isLocalServer`, loaders, EULA URL, error codes, `getAppLibErrorCode`.              |
| `features/local-servers/queries.ts`                                | feature  | `localServerKeys` and query options for status and `server.properties`.             |
| `features/local-servers/use-local-server-status.ts`                | feature  | `useLocalServerStatus(id, enabled)`: `state`, `exitCode`, `active`.                 |
| `features/local-servers/actions-context.ts`                        | feature  | Root provider: start, stop, kill, restart, create, duplicate, plus status events.   |
| `features/local-servers/local-server-modals.vue`                   | feature  | Creation flow, EULA, duplicate and disabled-content modals; `install_job` listener. |
| `features/local-servers/local-servers-section.vue`                 | feature  | Servers tab list, reusing `LibrarySection` in the `local-servers` scope.            |
| `features/local-servers/pages/servers-page.vue`                    | feature  | Servers route: local servers above the unchanged Hosting page.                      |
| `features/instances/settings-modal/server-properties-settings.vue` | feature  | `server.properties` settings tab.                                                   |
| `providers/setup/app-event-codec.ts`                               | provider | Normalizes the `local_server` event and `install_job.disabled_client_only`.         |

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
import { injectInstancePage } from '@/pages/instance/instance-context'

injectInstancePage().openSettings('server-properties')

injectInstanceActions().openSettings(instance, 'server-properties')
```

For local servers, `server-properties` is added. `window`, `sandbox`, `sharing` and `syncing` are hidden. `java` and `hooks` stay. Installation offers only `LOCAL_SERVER_LOADERS`.

The `server-properties` tab:

- shows common fields plus an advanced key/value list in file order;
- saves the full ordered list;
- blocks saving while an advanced row has no name or reuses another row's key;
- shows `invalid_server_property` next to the field, or at form level when the key cannot be matched;
- offers Restart when the response has `restart_required`.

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

To exclude local servers from a new picker that would play, launch or use client features:

```ts
import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { isLocalServer } from '@/features/local-servers/local-server'
import { instanceListQueryOptions } from '@/pages/instance/query-options'

const instancesQuery = useQuery(instanceListQueryOptions())
const clientInstances = computed(() => (instancesQuery.data.value ?? []).filter((instance) => !isLocalServer(instance)))
```

## Adding a local-server command

1. **Rust:** add the command to `apps/app/src/api/local_server.rs`, register it in the plugin's `invoke_handler` and in `apps/app/build.rs`. Its permission comes from `local-server:default` in `apps/app/capabilities/plugins.json`. See [the app README](../../../../app/README.md#local-servers).
2. **Wrapper:** add a function to `platform/app-lib/local-servers/commands.ts`. Arguments are camelCase in `invoke` and snake_case in Rust; return types go in `types.ts`.

   ```ts
   /** Saves the server's world to disk. */
   export function saveLocalServerWorld(instanceId: string): Promise<null> {
   	return invoke('plugin:local-server|local_server_save_world', { instanceId })
   }
   ```

3. **Query or mutation:** reads get a key in `localServerKeys` and a query-options factory in `queries.ts`. Writes use `useMutation` in the component, then `setQueryData` or `invalidateQueries` on the affected keys. Commands that change process state belong in the actions context, through `runStatusCommand` so the revision guard applies.
4. **Events:** if the command emits a new or changed app event, regenerate the bindings with `pnpm app:dev` (see `src/generated/app-events/README.md`). Then add or update the case in `decodeAppEvent` (`providers/setup/app-event-codec.ts`): unit enums go through `unitVariant`, and `Option` fields become `nullable`. An unhandled tag throws and drops the event.
5. **Errors:** if the frontend reacts to a new error code, add it to `LOCAL_SERVER_ERROR_CODES` and branch on `getAppLibErrorCode(error)`.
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
- The disabled-content prompt queue is kept in memory only and is lost on reload.
- Any new client-only picker that forgets the `isLocalServer` filter will offer local servers.
