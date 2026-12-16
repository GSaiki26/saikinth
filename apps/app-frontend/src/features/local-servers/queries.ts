import { queryOptions } from '@tanstack/vue-query'

import {
	getLocalServerProperties,
	getLocalServerStatus,
} from '@/platform/app-lib/local-servers/commands'

/** Query keys of local-server data. `all` matches every one of them. */
export const localServerKeys = {
	all: ['local-servers'] as const,
	status: (instanceId: string) => ['local-servers', 'status', instanceId] as const,
	properties: (instanceId: string) => ['local-servers', 'properties', instanceId] as const,
}

/** Kept current by `local_server` app events; see `setupLocalServerActionsProvider`. */
export function localServerStatusQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: localServerKeys.status(instanceId),
		networkMode: 'always',
		queryFn: () => getLocalServerStatus(instanceId),
	})
}

/** Always refetched on mount so the settings tab never edits a stale file. */
export function localServerPropertiesQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: localServerKeys.properties(instanceId),
		networkMode: 'always',
		queryFn: () => getLocalServerProperties(instanceId),
		staleTime: 0,
	})
}
