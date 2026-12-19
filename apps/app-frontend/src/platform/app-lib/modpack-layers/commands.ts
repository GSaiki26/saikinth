import { invoke } from '@tauri-apps/api/core'

import type { InstallJobSnapshot } from '@/helpers/install'
import { adaptContentItems } from '@/helpers/instance'
import type { CacheBehaviour } from '@/helpers/types'

import type {
	ConflictChoice,
	LocalModpackPublishRequest,
	LocalModpackRevision,
	LocalModpackRevisionSummary,
	LocalModpackSelection,
	LocalModpackSummary,
	PackLayer,
	PackLayerContentItem,
	PackLayerPlan,
	PackLayerSource,
} from './types'

/** Lists the modpack layers applied to an instance, ordered by position. */
export function listModpackLayers(instanceId: string): Promise<PackLayer[]> {
	return invoke('plugin:instance|instance_modpack_layers_list', { instanceId })
}

/** Lists the files a modpack layer declares, with how each installed file relates to it. */
export async function getModpackLayerContent(
	instanceId: string,
	layerId: string,
	cacheBehaviour?: CacheBehaviour,
): Promise<PackLayerContentItem[]> {
	const items = await invoke<PackLayerContentItem[]>(
		'plugin:instance|instance_modpack_layer_content',
		{ instanceId, layerId, cacheBehaviour },
	)
	return adaptContentItems(items)
}

/**
 * Plans importing a modpack as a new layer without changing any file. Rejects with
 * `modpack_layer_not_allowed` or `modpack_layer_self_import` when the import is refused.
 */
export function planModpackLayerImport(
	instanceId: string,
	source: PackLayerSource,
): Promise<PackLayerPlan> {
	return invoke('plugin:instance|instance_modpack_layer_plan_import', { instanceId, source })
}

/**
 * Starts an install job that applies a planned import. Rejects with `modpack_plan_expired` when the
 * plan is gone or its inputs changed, and `modpack_layer_conflict_unresolved` when a conflict has
 * no choice.
 */
export function importModpackLayer(
	instanceId: string,
	planId: string,
	choices: ConflictChoice[],
): Promise<InstallJobSnapshot> {
	return invoke('plugin:instance|instance_modpack_layer_import', { instanceId, planId, choices })
}

/**
 * Starts an install job that removes a layer. With `keepFiles` its files stay as local content,
 * otherwise files no other layer provides are deleted.
 */
export function removeModpackLayer(
	instanceId: string,
	layerId: string,
	keepFiles: boolean,
): Promise<InstallJobSnapshot> {
	return invoke('plugin:instance|instance_modpack_layer_remove', { instanceId, layerId, keepFiles })
}

/** Lists the modpacks kept by the app. */
export function listLocalModpacks(): Promise<LocalModpackSummary[]> {
	return invoke('plugin:instance|local_modpack_list')
}

/**
 * Publishes an instance's selected files as a followable modpack: a new pack, or a new revision
 * of `localModpackId`. Instances following the pack then see an update.
 */
export function publishLocalModpack(
	request: LocalModpackPublishRequest,
): Promise<LocalModpackRevision> {
	return invoke('plugin:instance|local_modpack_publish', { ...request })
}

/** Writes a revision of a kept modpack (the latest when omitted) to a `.mrpack` file. */
export function exportLocalModpackFile(
	localModpackId: string,
	exportPath: string,
	revision?: number,
): Promise<void> {
	return invoke('plugin:instance|local_modpack_export_file', {
		localModpackId,
		revision,
		exportPath,
	})
}

/** Lists a kept modpack's revisions, newest first, with the layers applied from each. */
export function listLocalModpackRevisions(
	localModpackId: string,
): Promise<LocalModpackRevisionSummary[]> {
	return invoke('plugin:instance|local_modpack_revisions', { localModpackId })
}

/**
 * Deletes one revision of a kept modpack, removing its layers (and the files only they provide)
 * from every instance using it. Deleting the only remaining revision deletes the whole pack.
 * `confirmedInstanceIds` are the instances the user confirmed the removal for. Resolves once every
 * removal has finished. Rejects with `local_modpack_users_changed` (nothing changed) when the
 * instances using it differ from `confirmedInstanceIds`, `local_modpack_in_use_running` when an
 * affected instance is running, `local_modpack_delete_incomplete` when a removal failed after
 * others succeeded, or with the error of a failed removal.
 */
export function deleteLocalModpackRevision(
	localModpackId: string,
	revision: number,
	confirmedInstanceIds: string[],
): Promise<void> {
	return invoke('plugin:instance|local_modpack_delete_revision', {
		localModpackId,
		revision,
		confirmedInstanceIds,
	})
}

/**
 * Deletes a kept modpack with every revision, removing its layers from every instance using it.
 * Resolves once every removal has finished. Rejects like `deleteLocalModpackRevision`.
 */
export function deleteLocalModpack(
	localModpackId: string,
	confirmedInstanceIds: string[],
): Promise<void> {
	return invoke('plugin:instance|local_modpack_delete', { localModpackId, confirmedInstanceIds })
}

/**
 * The file selection a kept modpack was last published with, or `null` for packs published before
 * it was saved.
 */
export function getLocalModpackLastSelection(
	localModpackId: string,
): Promise<LocalModpackSelection | null> {
	return invoke('plugin:instance|local_modpack_last_selection', { localModpackId })
}

/**
 * Plans updating a layer to its latest available version without changing any file. Rejects with
 * `modpack_layer_not_allowed` when the instance's content is managed elsewhere.
 */
export function planModpackLayerUpdate(
	instanceId: string,
	layerId: string,
): Promise<PackLayerPlan> {
	return invoke('plugin:instance|instance_modpack_layer_plan_update', { instanceId, layerId })
}

/**
 * Starts an install job that applies a planned layer update. Rejects with `modpack_plan_expired`
 * when the plan is gone or its inputs changed. The job fails while the instance is running.
 */
export function updateModpackLayer(
	instanceId: string,
	layerId: string,
	planId: string,
	choices: ConflictChoice[],
): Promise<InstallJobSnapshot> {
	return invoke('plugin:instance|instance_modpack_layer_update', {
		instanceId,
		layerId,
		planId,
		choices,
	})
}

/** Turns following a layer's new versions on or off. */
export function setModpackLayerFollow(
	instanceId: string,
	layerId: string,
	follow: boolean,
): Promise<void> {
	return invoke('plugin:instance|instance_modpack_layer_set_follow', {
		instanceId,
		layerId,
		follow,
	})
}
