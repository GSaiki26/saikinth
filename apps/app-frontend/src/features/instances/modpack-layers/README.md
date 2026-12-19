# Modpack layers

Frontend for stacking several modpacks on one instance. Each modpack applied to an instance is a **layer**. Layer 0 is the modpack the instance was created from (its `modrinth_modpack` or `imported_modpack` link); imported modpacks stack above it in import order. When two layers provide the same mod, the newest version that fits the instance is used, and the user picks only when no version fits. Layers can follow new versions of their modpack, including modpacks published from your own instances.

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

This README covers the frontend. The commands are implemented in `packages/app-lib/src/api/instance/modpack_layers/` and `packages/app-lib/src/api/instance/local_modpacks/`, and exposed on the `instance` Tauri plugin. Their arguments, behaviour and error codes are documented in [the app README](../../../../../app/README.md#modpack-layers).

## Design decisions

These decisions shape the UI. Change them only together with the backend.

| Topic                       | Decision                                                                                                                                                                                                        |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Same mod in two layers      | Use the newest Modrinth version of the mod that fits the instance's game version, loader and release channel. Ask the user only when none fits.                                                                 |
| Same non-mod file           | The layer imported first wins; the other is shown as a conflict. `servers.dat` server lists are merged.                                                                                                         |
| Game version or loader      | A pack for another game version or loader is refused (the plan shows why). Only a different loader version is accepted; the highest wins.                                                                       |
| Local edits                 | A file whose contents differ from what its layer declares is an override. It stays local, shows "Modified" in the Content tab, and is never overwritten by pack changes.                                        |
| Detach and Remove           | Detach keeps the files as your own content. Remove deletes the files no other layer provides; files another layer also provides switch to that layer's version.                                                 |
| Following                   | Changes flow from pack to instance only. A new version marks the layer "Update available"; it is applied only when the user clicks Update. No silent background changes.                                        |
| Running instance            | Files never change while the instance or server runs. Update is disabled until it stops.                                                                                                                        |
| Version clash during update | When a background update can't resolve a clash, the current version is kept and the layer is flagged "Needs attention".                                                                                         |
| What can be followed        | Only modpacks kept by the app: Modrinth projects and your published packs. A `.mrpack` file is imported once. A file carrying a known `saikinth-pack.json` revision becomes a local layer that can be followed. |
| New revisions               | Only through an explicit "Publish as followable pack". Publishing a new revision is offered from the pack's source instance, or from any instance once that one is deleted.                                     |
| Remotely managed content    | Refused for server-project instances, Modrinth Hosting and shared-instance members. Allowed for shared-instance owners and local servers.                                                                       |
| Name and icon               | Only layer 0 names the instance and sets its icon.                                                                                                                                                              |
| Order                       | Import order. There is no reordering.                                                                                                                                                                           |
| Published packs             | They list the layers they contain, so importing one next to its base pack doesn't flag every shared mod. Packs published from a local server mark their mods as server-side.                                    |
| Older instances             | Packs imported before this feature are not followed. Re-import to follow.                                                                                                                                       |

## Module map

| Module                                                           | Layer    | Responsibility                                                                                                                  |
| ---------------------------------------------------------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------- |
| `platform/app-lib/modpack-layers/commands.ts`                    | platform | One `invoke('plugin:instance\|…')` wrapper per command. No Vue, no queries. `getModpackLayerContent` runs `adaptContentItems`.  |
| `platform/app-lib/modpack-layers/types.ts`                       | platform | `PackLayer`, `PackLayerSource`, `PackLayerPlan`, `PackConflict`, `ConflictChoice`, `PackLayerContentItem`, local modpack types. |
| `platform/dialogs.ts`                                            | platform | `pickModpackFile(name)` and `pickModpackSavePath(defaultName, name)`; both resolve `null` on cancel.                            |
| `features/instances/modpack-layers/modpack-layer.ts`             | feature  | `MODPACK_LAYER_ERROR_CODES` and `hasLocallyManagedContent(instance)`, the menu gate.                                            |
| `features/instances/modpack-layers/layer-plan.ts`                | feature  | `modpackLayerErrorMessage(code)`, `allConflictsChosen(plan, selections)`, `buildConflictChoices(plan, selections)`.             |
| `features/instances/modpack-layers/queries.ts`                   | feature  | `modpackLayerKeys`, `localModpackKeys`, `modrinthModpackKeys` and their query options.                                          |
| `features/instances/modpack-layers/layer-cards.ts`               | feature  | `modpackLayerCard(layer, options)` builds a layer's `ManagedContentData`; `formatLayerVersion`.                                 |
| `features/instances/modpack-layers/use-managed-content-cards.ts` | feature  | `useManagedContentCards`: the instance link card plus one card per extra layer for the Content tab.                             |
| `features/instances/modpack-layers/import-modal.vue`             | feature  | Import flow: source, Modrinth search or your modpacks, plan review, import.                                                     |
| `features/instances/modpack-layers/plan-review.vue`              | feature  | Shared plan summary, auto-resolved mods, conflict pickers and incompatibility notice. `v-model:selections`.                     |
| `features/instances/modpack-layers/update-layer-modal.vue`       | feature  | Plans and applies a layer update with the same review.                                                                          |
| `features/instances/modpack-layers/remove-layer-modal.vue`       | feature  | Confirms Detach or Remove.                                                                                                      |
| `features/instances/modpack-layers/local-modpacks-modal.vue`     | feature  | "Your modpacks": published packs, Export file, revision lists and the in-modal delete confirmation.                             |
| `features/instances/modpack-layers/local-modpack-revisions.vue`  | feature  | One pack's revisions with "Used by", Export and Delete per revision.                                                            |
| `features/instances/instance-actions/context.ts`                 | feature  | `InstanceActionsContext` entries that open the modals above.                                                                    |
| `features/instances/instance-actions/instance-action-modals.vue` | feature  | Hosts the modals and a root `ExportModal`; mounted once in `App.vue`.                                                           |
| `features/instances/use-instance-menu.ts`                        | feature  | "Import modpack…" and "Export to modpack…" menu entries.                                                                        |
| `components/ui/ExportModal.vue` (legacy)                         | legacy   | Export file, plus "Publish as followable pack" and the "Your modpacks" button.                                                  |
| `pages/instance/content/index.vue` (legacy)                      | legacy   | Provides `managedContents` to the content tab, shows one layer's files in the managed content modal.                            |
| `components/ui/download-manager/*` (legacy)                      | legacy   | Titles and stage weights of the layer install jobs.                                                                             |

The shared card UI lives in `packages/ui/src/layouts/shared/content-tab/` (`managedContents`, `ManagedContentData.status`, `action`, `overflowOptions`, `hideSettings`, and `ContentItem.provenance`).

## Commands

Every command is on the `instance` plugin. Arguments are camelCase, and the modpack-layer types are camelCase too, because the backend serializes them that way.

| Wrapper                        | Command                              | Returns                         |
| ------------------------------ | ------------------------------------ | ------------------------------- |
| `listModpackLayers`            | `instance_modpack_layers_list`       | `PackLayer[]`                   |
| `getModpackLayerContent`       | `instance_modpack_layer_content`     | `PackLayerContentItem[]`        |
| `planModpackLayerImport`       | `instance_modpack_layer_plan_import` | `PackLayerPlan`                 |
| `importModpackLayer`           | `instance_modpack_layer_import`      | `InstallJobSnapshot`            |
| `planModpackLayerUpdate`       | `instance_modpack_layer_plan_update` | `PackLayerPlan`                 |
| `updateModpackLayer`           | `instance_modpack_layer_update`      | `InstallJobSnapshot`            |
| `removeModpackLayer`           | `instance_modpack_layer_remove`      | `InstallJobSnapshot`            |
| `setModpackLayerFollow`        | `instance_modpack_layer_set_follow`  | `void`                          |
| `listLocalModpacks`            | `local_modpack_list`                 | `LocalModpackSummary[]`         |
| `publishLocalModpack`          | `local_modpack_publish`              | `LocalModpackRevision`          |
| `exportLocalModpackFile`       | `local_modpack_export_file`          | `void`                          |
| `listLocalModpackRevisions`    | `local_modpack_revisions`            | `LocalModpackRevisionSummary[]` |
| `deleteLocalModpackRevision`   | `local_modpack_delete_revision`      | `void`                          |
| `deleteLocalModpack`           | `local_modpack_delete`               | `void`                          |
| `getLocalModpackLastSelection` | `local_modpack_last_selection`       | `LocalModpackSelection \| null` |

`exportLocalModpackFile(id, path, revision?)` writes the latest revision when `revision` is omitted. The delete commands resolve only once every removal job has finished, so they can take a while.

`PackLayer.syncStatus` is one of `up_to_date`, `update_available`, `pending`, `applying`, `needs_attention` or `error`. `latestAvailable` is a Modrinth version id, or a revision number for local packs.

## Menu entries and gating

`use-instance-menu.ts` adds two entries to the Library card menu. Both apply to clients and local servers.

| Entry                | Shown when                           | Disabled when                                            | Opens                     |
| -------------------- | ------------------------------------ | -------------------------------------------------------- | ------------------------- |
| "Import modpack…"    | `hasLocallyManagedContent(instance)` | playing, not installed, quarantined, or `content_locked` | `importModpack(instance)` |
| "Export to modpack…" | `hasLocallyManagedContent(instance)` | not installed, or quarantined                            | `exportModpack(instance)` |

`hasLocallyManagedContent` is false for `server_project`, `server_project_modpack` and `modrinth_hosting` links, and for shared instances the user doesn't own. The backend enforces the same rule and rejects with `modpack_layer_not_allowed`.

```ts
import { hasLocallyManagedContent } from '@/features/instances/modpack-layers/modpack-layer'
import { injectInstanceActions } from '@/features/instances/instance-actions/context'

const { importModpack } = injectInstanceActions()

if (hasLocallyManagedContent(instance)) importModpack(instance)
```

The instance page header keeps its own "Export modpack" button, which opens the page's `ExportModal`; it now publishes too.

## Import flow

`import-modal.vue` moves through the stages `source → modrinth | local → plan`.

1. **Source.** Three options:
   - **From a file:** `pickModpackFile` (`.mrpack`), then a plan with `{ type: 'file', path }`.
   - **From Modrinth:** search through the api client (`project_type:modpack`, the instance's game version, its loader as a category unless vanilla, 20 results, debounced 300 ms). Picking a project lists its versions from the app cache, filtered to the instance's game version and loader, newest first. Then a plan with `{ type: 'modrinth', projectId, versionId }`.
   - **From your modpacks:** `listLocalModpacks()`, then a plan with `{ type: 'local', localModpackId }`. "Manage your modpacks" opens the "Your modpacks" list.
2. **Plan.** `planModpackLayerImport(instanceId, source)` is a dry run: nothing changes on disk. `plan-review.vue` shows how many files are added, replaced and removed, the mods resolved automatically, one picker per conflict, or why the pack is incompatible.
3. **Import.** `importModpackLayer(instanceId, planId, choices)` starts an `import_modpack_layer` install job and the modal closes. Progress and failure belong to the download manager.

Import stays disabled until every conflict has a choice and the plan has no incompatibility. A project conflict is settled by a version, a file conflict by the layer whose file wins; `buildConflictChoices` sends `versionId` or `layerId` accordingly.

```ts
import { allConflictsChosen, buildConflictChoices } from '@/features/instances/modpack-layers/layer-plan'
import { importModpackLayer, planModpackLayerImport } from '@/platform/app-lib/modpack-layers/commands'

const plan = await planModpackLayerImport(instanceId, { type: 'modrinth', projectId, versionId })

// selections: conflict index → picked option index, filled by plan-review.vue
if (!plan.incompatible && allConflictsChosen(plan, selections)) {
	const job = await importModpackLayer(instanceId, plan.planId, buildConflictChoices(plan, selections))
}
```

**Plan expiry.** A plan is kept by the backend for a while and bound to the inputs it was made from (the instance's files and the pack archive). If they changed, applying rejects with `modpack_plan_expired`. The modal then plans again with the same source and shows "The instance changed since this check, so it was checked again" instead of failing.

**Stale responses.** Every plan request increments a `planRequest` counter. A response is applied only if no newer request started, so going back or picking another version never shows an old plan.

## Content tab cards

`useManagedContentCards` returns `managedContents` for the `ContentManagerContext`:

1. The instance link card, unchanged: linked modpack (version switch, settings), server project or shared instance.
2. One card per extra layer, built by `modpackLayerCard`. When the link is `modrinth_modpack` or `imported_modpack`, layer 0 belongs to the link card and is skipped, even while that card is hidden.

A layer card shows the pack's name, icon, project and version links and a content summary. Layer cards have no settings button (`hideSettings`).

**Status pill** (`status`), from `syncStatus`:

| `syncStatus`       | Pill              | Tone   |
| ------------------ | ----------------- | ------ |
| `update_available` | Update available  | brand  |
| `pending`          | Waiting to update | blue   |
| `applying`         | Updating…         | blue   |
| `needs_attention`  | Needs attention   | orange |
| `error`            | Update failed     | red    |
| `up_to_date`       | none              |        |

**Update** (`action`) appears in the footer for `update_available`, `pending`, `needs_attention`, and for `error` when a newer version is known. It is disabled with "Stop the instance to update" while the instance runs, and opens `reviewModpackLayerUpdate`.

**Overflow menu** (`overflowOptions`): "Follow updates" or "Stop following updates" (not for file layers), Detach and Remove.

**View content** shows only that layer's files: `layerOfCard(managed)` finds the layer and the page loads `getModpackLayerContent` into the managed content modal.

**Modified badge.** Each layer file carries a `provenance`: `pack` (as declared), `resolved` (the version chosen by the resolver) or `override` (changed locally). Overrides are not hidden as managed files: they show in the main content list with an orange "Modified" pill, which the ui derives from `provenance === 'override'`.

## Update, Follow, Detach and Remove

- **Update** (`update-layer-modal.vue`): `planModpackLayerUpdate(instanceId, layerId)` → the same plan review → `updateModpackLayer(instanceId, layerId, planId, choices)` → `update_modpack_layer` job. It always targets the latest version and shows "Updates X to Y", with local packs as "Revision N". Plan expiry re-plans as on import.
- **Follow:** `setModpackLayerFollow(instanceId, layerId, follow)`, then the layer list is invalidated whether it succeeded or not. The backend checks followed layers at startup and every 600 s.
- **Detach and Remove** (`remove-layer-modal.vue`): `removeModpackLayer(instanceId, layerId, keepFiles)` → `remove_modpack_layer` job. Detach passes `keepFiles: true`. The modal points to the other action as the alternative.

## Export, publish and "Your modpacks"

`components/ui/ExportModal.vue` is mounted on the instance page, on the Content tab and in `instance-action-modals.vue`. It injects `injectInstanceActions()`, so it must render under the root provider.

- **Export file** writes a one-off `.mrpack`, as before.
- **Publish as followable pack** calls `publishLocalModpack({ instanceId, localModpackId?, name, versionNumber, included, excluded })` with the same file selection. Without `localModpackId` it creates a new pack; with one, a new revision. "Publish to" offers a new pack or a new revision of a pack whose source is this instance or a deleted instance. On success it toasts "Published {name} revision {n}" and invalidates `localModpackKeys.all` and `modpackLayerKeys.all`; instances following the pack get `update_available`. The description goes into exported files only.
- **Remembered selection.** The backend saves `included` / `excluded` on the pack at every publish. Picking "Publish new revision of X" calls `getLocalModpackLastSelection(X)` and, once the default selection has loaded, replaces it with the saved one. Saved paths that are no longer export candidates (or are disabled, for included paths) are dropped; the folders they live in are listed to check. A `null` result (packs published before this existed) keeps the default. The preselect is skipped when another target was picked or the user changed the selection while it loaded; picking "New pack" or using Export file keeps the current selection.
- **Your modpacks** (`local-modpacks-modal.vue`) lists the packs the app keeps (name, game version, loader, latest revision). "Export file" asks for a path with `pickModpackSavePath`, calls `exportLocalModpackFile(id, path)`, then shows a popup with "Open in folder".
  - **Revisions.** Clicking a pack expands its revisions (`local-modpack-revisions.vue`, `localModpackKeys.revisions(id)`, loaded only while expanded): revision number, version, date, game version and loader, and "Used by N instances" with the instance names as a tooltip. Each row has Export (same flow, passing the revision) and Delete.
  - **Delete.** "Delete modpack" on a pack, or Delete on a revision, switches the modal to a confirmation stage instead of stacking a second modal. It fetches the pack's revisions again (`staleTime: 0`) and lists every affected instance with the revision it is on: that revision's `usedBy`, or `usedBy` across all revisions for a pack delete. Deleting the only remaining revision says the whole modpack is deleted. The text states that the pack's files are deleted from those instances (Remove semantics). Delete calls `deleteLocalModpackRevision` or `deleteLocalModpack`, shows a spinner and blocks closing until it resolves. `local_modpack_in_use_running` shows inline as "Stop these instances first" with the backend message, which names them; other errors go to `handleError(toError(error))`. Success or failure, it then invalidates `localModpackKeys.all` and `modpackLayerKeys.all`, since there is no local-modpack event.

```ts
import { localModpackKeys, modpackLayerKeys } from '@/features/instances/modpack-layers/queries'
import { publishLocalModpack } from '@/platform/app-lib/modpack-layers/commands'

const { id, revision } = await publishLocalModpack({
	instanceId,
	name: 'My pack',
	versionNumber: '1.0.0',
	included,
	excluded,
})
await Promise.all([queryClient.invalidateQueries({ queryKey: localModpackKeys.list() }), queryClient.invalidateQueries({ queryKey: modpackLayerKeys.all })])
```

## Download manager

Import, update and remove return an `InstallJobSnapshot`; the modals close once the job starts. Progress and failure arrive through `install_job` app events.

| `InstallJobKind`       | Title             |
| ---------------------- | ----------------- |
| `import_modpack_layer` | Importing modpack |
| `update_modpack_layer` | Updating modpack  |
| `remove_modpack_layer` | Removing modpack  |

The kinds have their own stage weights in `download-manager/install-job-progress.ts` (`stagesByKind`) and titles in `use-install-job-display.ts` (`kindMessages`). Both are typed `Record`s, so a new kind fails the type check until it is added.

> [!WARNING]
> The three kinds were added to the generated bindings in `src/generated/app-events/` by hand. Regenerate them with `pnpm app:dev` before a release; an unknown or misnumbered variant makes the decoder drop `install_job` events.

## Query keys and invalidation

| Key                                                  | Holds                                            | `staleTime`                                    |
| ---------------------------------------------------- | ------------------------------------------------ | ---------------------------------------------- |
| `modpackLayerKeys.list(instanceId)`                  | `PackLayer[]`                                    | 30 s                                           |
| `modpackLayerKeys.content(instanceId, layerId)`      | `PackLayerContentItem[]`                         | 30 s                                           |
| `localModpackKeys.list()`                            | `LocalModpackSummary[]` (`retry: false`)         | 30 s                                           |
| `localModpackKeys.revisions(localModpackId)`         | `LocalModpackRevisionSummary[]` (`retry: false`) | 30 s; fetched with 0 for a delete confirmation |
| `modrinthModpackKeys.search(q, gameVersion, loader)` | Modrinth search results                          | 60 s                                           |
| `modrinthModpackKeys.versions(projectId)`            | Project versions from the app cache              | 60 s                                           |
| `modrinthModpackKeys.titles(projectIds)`             | Project titles from the app cache                | 60 s                                           |

Keys are hierarchical: `localModpackKeys.all` matches the list and every pack's revisions, `modpackLayerKeys.instance(id)` matches the list and every layer's content, and `modpackLayerKeys.contents(id)` matches every layer's content.

| Trigger                                           | Invalidates                                                          |
| ------------------------------------------------- | -------------------------------------------------------------------- |
| `instance` event `edited` or `synced`             | `modpackLayerKeys.instance(id)`                                      |
| Content tab refresh, unlink                       | `modpackLayerKeys.instance(id)`                                      |
| Follow toggle                                     | `modpackLayerKeys.list(id)`                                          |
| Publish                                           | `localModpackKeys.all` and `modpackLayerKeys.all`                    |
| Delete a revision or a pack (success or failure)  | `localModpackKeys.all` and `modpackLayerKeys.all`                    |
| Optimistic content edits (toggle, update, delete) | Patch, then roll back or invalidate, `modpackLayerKeys.contents(id)` |

Modal queries are gated by an `isOpen` ref, so nothing loads while a modal is closed.

## Error codes

Branch with `getAppLibErrorCode(error)` (from `features/local-servers/local-server.ts`) against `MODPACK_LAYER_ERROR_CODES`:

| Key                        | Code                                | Handling                                                                                |
| -------------------------- | ----------------------------------- | --------------------------------------------------------------------------------------- |
| `incompatible`             | `modpack_layer_incompatible`        | Inline: different game version or loader                                                |
| `conflictUnresolved`       | `modpack_layer_conflict_unresolved` | Inline: a conflict has no choice                                                        |
| `selfImport`               | `modpack_layer_self_import`         | Inline: a pack can't go into the instance it came from                                  |
| `planExpired`              | `modpack_plan_expired`              | Plans again automatically and shows a notice                                            |
| `notAllowed`               | `modpack_layer_not_allowed`         | Inline: content managed by a server or shared instance                                  |
| `localModpackInUseRunning` | `local_modpack_in_use_running`      | Inline in the delete confirmation: "Stop these instances first" and the backend message |

`modpackLayerErrorMessage(code)` returns the inline message, or `undefined` for anything else, which then goes to `handleError(toError(error))`. `local_modpack_in_use_running` is handled by `local-modpacks-modal.vue` itself because it shows the backend message. A failed removal during a delete rejects with that job's error (often `launcher_error`) and a concurrent new user with `internal_error`; both go to `handleError`.

## Adding a layer action

Example: a "Repair" entry on layer cards.

1. **Wrapper:** add the command to `platform/app-lib/modpack-layers/commands.ts`, with a doc comment naming the codes it rejects with. Commands that change files return an `InstallJobSnapshot`.

   ```ts
   /** Starts an install job that reinstalls a layer's files. */
   export function repairModpackLayer(instanceId: string, layerId: string): Promise<InstallJobSnapshot> {
   	return invoke('plugin:instance|instance_modpack_layer_repair', { instanceId, layerId })
   }
   ```

2. **Card:** add an option to `layerOverflowOptions` in `layer-cards.ts` with a new callback in `ModpackLayerCardOptions`, or set `action` when it is the card's main action. Wire the callback in `useManagedContentCards`.

   ```ts
   {
   	id: 'repair-layer',
   	label: formatMessage(messages.repairLayer),
   	icon: WrenchIcon,
   	action: () => options.onRepair(layer),
   },
   ```

3. **Modal (optional):** if it needs confirmation or a plan review, add a modal next to the others with `show(...)`/`hide()` via `defineExpose`, a `reset()` on hide and a `submitting` guard. Mount it in `instance-action-modals.vue` and add an entry to `InstanceActionsContext`. Callers never touch modal refs. Reuse `plan-review.vue` and the plan-expiry handling for plan → apply flows.
4. **Job kind:** a new install job kind needs the Rust enum, regenerated bindings, a case in `stagesByKind` and in `kindMessages`.
5. **Cache:** invalidate `modpackLayerKeys.list(id)` or `modpackLayerKeys.instance(id)` when the action finishes without an `instance` event.
6. **Errors and i18n:** add new codes to `MODPACK_LAYER_ERROR_CODES` and, when shown inline, to the map in `layer-plan.ts`. Strings go through `defineMessages`; `pnpm prepr:frontend:app` extracts them.

## Known gaps

- The backend never sets `applying` or `pending`. A running instance is refused rather than queued, so cards don't show "Updating…" or "Waiting to update" today; the UI relies on the instance busy state and the "Stop the instance to update" tooltip.
- The backend refuses an import or update for a running instance without an error code, so it shows as a generic toast. The menu entry is disabled while playing, but the instance can start after the modal opened.
- "Your modpacks" opened from the import or export modal stacks a second modal on top of the first.
- The UI always updates to the latest version; there is no way to pick an older target.
- Modrinth search, version list and "Your modpacks" list query errors are silent and render as empty lists. Revision list errors are toasted.
- A delete confirmation lists the users at the time it opened. A layer that starts using the revision after it opened is removed without being listed; one that appears while the removals run makes the backend fail the delete with `internal_error`.
- When a delete fails partway, the layers already removed stay removed while the revision stays; the toast shows only the failure.
- Job failures after a modal closed are visible only in the download manager.
- The layer content modal reports load errors with `error as Error` instead of `toError`.
