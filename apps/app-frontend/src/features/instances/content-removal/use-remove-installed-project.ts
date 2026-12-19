import type { Labrinth } from '@modrinth/api-client'
import type { ContentItem } from '@modrinth/ui'
import { type QueryClient, useMutation, useQueryClient } from '@tanstack/vue-query'

import { isManagedInstanceContent } from '@/composables/instances/use-managed-content-policy'
import { findDependentItems } from '@/features/instances/content/content-items'
import { modpackLayerKeys } from '@/features/instances/modpack-layers/queries'
import {
	instanceContentQueryOptions,
	instanceDetailQueryOptions,
	instanceKeys,
} from '@/features/instances/queries'
import { get_version_many } from '@/helpers/cache.js'
import { remove_project, set_synced_option, toggle_disable_project } from '@/helpers/instance'
import { syncedOptionsKeys } from '@/helpers/synced-options'
import { remove_synced_pack, syncedPackKeys } from '@/helpers/synced-packs'
import type { GameInstance } from '@/helpers/types'

import { removableContentByProject } from './removable-content'

/** Asks to remove every file of an installed project from one instance. */
export interface RemoveInstalledProjectRequest {
	instanceId: string
	projectId: string
	/** Click that started the removal; Shift skips the confirmation like on the Content tab. */
	event?: MouseEvent
}

/** The removable files of one project and the rest of the instance's content list. */
export interface RemovalPlan {
	instance: GameInstance
	items: ContentItem[]
	remainingItems: ContentItem[]
}

/** Where synced packs are deleted: here only (turns on this instance's override) or everywhere. */
export type SyncedRemovalChoice = 'here' | 'all'

export interface RemoveItemsVariables {
	instanceId: string
	items: ContentItem[]
	syncedChoice?: SyncedRemovalChoice
	/** Content to disable once the files are gone, like the Content tab's dependency option. */
	disableAfter?: ContentItem[]
}

/** Reads the instance and its content fresh. */
async function loadInstanceContent(queryClient: QueryClient, instanceId: string) {
	const [instance, content] = await Promise.all([
		queryClient.fetchQuery(instanceDetailQueryOptions(instanceId)),
		queryClient.fetchQuery({ ...instanceContentQueryOptions(instanceId), staleTime: 0 }),
	])
	return { instance, contentItems: content.contentItems ?? [] }
}

/**
 * Returns the files of `projectId` that can be removed from the instance (empty when the project
 * is missing or managed by a modpack/shared source), with the rest of the instance's content.
 */
export async function loadRemovalPlan(
	queryClient: QueryClient,
	instanceId: string,
	projectId: string,
): Promise<RemovalPlan> {
	const { instance, contentItems } = await loadInstanceContent(queryClient, instanceId)
	const items = removableContentByProject(instance, contentItems).get(projectId) ?? []
	const removingIds = new Set(items.map((item) => item.id))
	return {
		instance,
		items,
		remainingItems: contentItems.filter((item) => !removingIds.has(item.id)),
	}
}

/** Returns the files of `projectId` that can be removed from the instance. */
export async function loadRemovableProjectItems(
	queryClient: QueryClient,
	instanceId: string,
	projectId: string,
): Promise<ContentItem[]> {
	return (await loadRemovalPlan(queryClient, instanceId, projectId)).items
}

/** Returns the ids of every project that can be removed from the instance. */
export async function loadRemovableProjectIds(
	queryClient: QueryClient,
	instanceId: string,
): Promise<Set<string>> {
	const { instance, contentItems } = await loadInstanceContent(queryClient, instanceId)
	return new Set(removableContentByProject(instance, contentItems).keys())
}

/**
 * Content left in the instance that requires one of the removed files, the same check as the
 * Content tab. Server-project instances are skipped there too.
 */
export async function findRemovalDependents({ instance, items, remainingItems }: RemovalPlan) {
	const linkType = instance.link?.type
	if (linkType === 'server_project' || linkType === 'server_project_modpack') return []
	const versionIds = [
		...new Set(remainingItems.map((item) => item.version?.id).filter((id): id is string => !!id)),
	]
	if (versionIds.length === 0) return []
	const versions = (await get_version_many(versionIds)) as Labrinth.Versions.v2.Version[]
	return findDependentItems(items, remainingItems, versions)
}

/** Dependents the removal may disable: plain files the Content tab lets the user toggle. */
export function disableableDependents(instance: GameInstance, dependents: ContentItem[]) {
	return dependents.filter(
		(item) =>
			item.enabled &&
			!!item.file_path &&
			!item.synced_pack &&
			!isManagedInstanceContent(instance, item),
	)
}

/** Turns on this instance's synced-pack override for the option of each synced item. */
async function overrideSyncedOptions(
	queryClient: QueryClient,
	instanceId: string,
	items: ContentItem[],
) {
	const options = new Set(
		items
			.filter((item) => item.synced_pack)
			.map((item) => (item.project_type === 'resourcepack' ? 'resource_packs' : 'data_packs')),
	)
	for (const option of options) {
		const updated = await set_synced_option(instanceId, option, false)
		queryClient.setQueryData(instanceKeys.detail(instanceId), updated)
	}
}

/**
 * Removes content files with the Content tab's commands and invalidates every cache that lists the
 * instance's content. Synced packs follow `syncedChoice`. Disabling dependents afterwards is
 * best-effort: its first failure is returned instead of thrown, since the files are already gone.
 */
export function useRemoveInstalledProject() {
	const queryClient = useQueryClient()

	const mutation = useMutation({
		networkMode: 'always',
		mutationFn: async ({
			instanceId,
			items,
			syncedChoice,
			disableAfter = [],
		}: RemoveItemsVariables) => {
			if (syncedChoice === 'here') await overrideSyncedOptions(queryClient, instanceId, items)

			const removedPackIds = new Set<string>()
			await Promise.all(
				items.flatMap((item) => {
					const packId = item.synced_pack?.id
					if (packId && syncedChoice === 'all') {
						if (removedPackIds.has(packId)) return []
						removedPackIds.add(packId)
						return [remove_synced_pack(packId)]
					}
					return item.file_path ? [remove_project(instanceId, item.file_path)] : []
				}),
			)

			const disabled = await Promise.allSettled(
				disableAfter.flatMap((item) =>
					item.file_path ? [toggle_disable_project(instanceId, item.file_path, false)] : [],
				),
			)
			const failure = disabled.find((result) => result.status === 'rejected')
			return { disableError: failure ? (failure.reason as unknown) : null }
		},
		onSettled: (_data, _error, { instanceId, items }) => {
			const synced = items.some((item) => item.synced_pack)
			return Promise.all([
				queryClient.invalidateQueries({
					queryKey: synced ? instanceKeys.all : instanceKeys.content(instanceId),
				}),
				queryClient.invalidateQueries({
					queryKey: instanceKeys.installedProjectIds(instanceId, 'content'),
				}),
				queryClient.invalidateQueries({ queryKey: instanceKeys.linkedContent(instanceId) }),
				queryClient.invalidateQueries({ queryKey: modpackLayerKeys.contents(instanceId) }),
				...(synced
					? [
							queryClient.invalidateQueries({ queryKey: syncedPackKeys.all }),
							queryClient.invalidateQueries({ queryKey: syncedOptionsKeys.instanceAll }),
						]
					: []),
			])
		},
	})

	return {
		loadRemovalPlan: (instanceId: string, projectId: string) =>
			loadRemovalPlan(queryClient, instanceId, projectId),
		removeItems: mutation.mutateAsync,
	}
}
