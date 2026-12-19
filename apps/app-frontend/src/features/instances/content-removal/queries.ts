import { type QueryClient, queryOptions } from '@tanstack/vue-query'

import { instanceKeys } from '@/pages/instance/query-options'

import { loadRemovableProjectIds } from './use-remove-installed-project'

/** Keys live under the instance content key, so content invalidation also refreshes them. */
export const contentRemovalKeys = {
	projectIds: (instanceId: string) =>
		[...instanceKeys.content(instanceId), 'removable-project-ids'] as const,
}

/** Ids of the projects the Content tab would let the user delete from the instance. */
export function removableProjectIdsQueryOptions(queryClient: QueryClient, instanceId: string) {
	return queryOptions({
		queryKey: contentRemovalKeys.projectIds(instanceId),
		networkMode: 'always',
		queryFn: () => loadRemovableProjectIds(queryClient, instanceId),
		staleTime: 30_000,
	})
}
