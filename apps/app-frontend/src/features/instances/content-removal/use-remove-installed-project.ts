import type { ContentItem } from '@modrinth/ui'
import { type QueryClient, useMutation, useQueryClient } from '@tanstack/vue-query'

import { modpackLayerKeys } from '@/features/instances/modpack-layers/queries'
import { remove_project } from '@/helpers/instance'
import {
	instanceContentQueryOptions,
	instanceDetailQueryOptions,
	instanceKeys,
} from '@/pages/instance/query-options'

import { removableContentByProject } from './removable-content'

/** Asks to remove every file of an installed project from one instance. */
export interface RemoveInstalledProjectRequest {
	instanceId: string
	projectId: string
	/** Click that started the removal; Shift skips the confirmation like on the Content tab. */
	event?: MouseEvent
}

/** Reads the instance and its content fresh and groups the removable files by project. */
async function loadRemovableContent(queryClient: QueryClient, instanceId: string) {
	const [instance, content] = await Promise.all([
		queryClient.fetchQuery(instanceDetailQueryOptions(instanceId)),
		queryClient.fetchQuery({ ...instanceContentQueryOptions(instanceId), staleTime: 0 }),
	])
	return removableContentByProject(instance, content.contentItems ?? [])
}

/**
 * Returns the files of `projectId` that can be removed from the instance, or an empty list when
 * the project is missing or managed by a modpack/shared source.
 */
export async function loadRemovableProjectItems(
	queryClient: QueryClient,
	instanceId: string,
	projectId: string,
): Promise<ContentItem[]> {
	return (await loadRemovableContent(queryClient, instanceId)).get(projectId) ?? []
}

/** Returns the ids of every project that can be removed from the instance. */
export async function loadRemovableProjectIds(
	queryClient: QueryClient,
	instanceId: string,
): Promise<Set<string>> {
	return new Set((await loadRemovableContent(queryClient, instanceId)).keys())
}

/**
 * Removes content files with the Content tab's command and invalidates every cache that lists the
 * instance's content.
 */
export function useRemoveInstalledProject() {
	const queryClient = useQueryClient()

	const mutation = useMutation({
		networkMode: 'always',
		mutationFn: async ({ instanceId, items }: { instanceId: string; items: ContentItem[] }) => {
			await Promise.all(
				items.flatMap((item) =>
					item.file_path ? [remove_project(instanceId, item.file_path)] : [],
				),
			)
		},
		onSettled: (_data, _error, { instanceId }) =>
			Promise.all([
				queryClient.invalidateQueries({ queryKey: instanceKeys.content(instanceId) }),
				queryClient.invalidateQueries({
					queryKey: instanceKeys.installedProjectIds(instanceId, 'content'),
				}),
				queryClient.invalidateQueries({ queryKey: instanceKeys.linkedContent(instanceId) }),
				queryClient.invalidateQueries({ queryKey: modpackLayerKeys.contents(instanceId) }),
			]),
	})

	return {
		loadRemovableItems: (instanceId: string, projectId: string) =>
			loadRemovableProjectItems(queryClient, instanceId, projectId),
		removeItems: mutation.mutateAsync,
	}
}
