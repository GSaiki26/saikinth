import { queryOptions } from '@tanstack/vue-query'

import {
	getLocalServerAccessLists,
	getLocalServerIcon,
	getLocalServerProperties,
	getLocalServerSharedAddress,
	getLocalServerStatus,
} from '@/platform/app-lib/local-servers/commands'

/** Query keys of local-server data. `all` matches every one of them. */
export const localServerKeys = {
	all: ['local-servers'] as const,
	status: (instanceId: string) => ['local-servers', 'status', instanceId] as const,
	properties: (instanceId: string) => ['local-servers', 'properties', instanceId] as const,
	icon: (instanceId: string) => ['local-servers', 'icon', instanceId] as const,
	accessLists: (instanceId: string) => ['local-servers', 'access-lists', instanceId] as const,
	sharedAddress: (instanceId: string) => ['local-servers', 'shared-address', instanceId] as const,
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

/** The server's `server-icon.png` as a data URL, `null` when it has none. */
export function localServerIconQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: localServerKeys.icon(instanceId),
		networkMode: 'always',
		queryFn: () => getLocalServerIcon(instanceId),
	})
}

/** Refetched on mount: a running server changes its lists through in-game commands too. */
export function localServerAccessListsQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: localServerKeys.accessLists(instanceId),
		networkMode: 'always',
		queryFn: () => getLocalServerAccessLists(instanceId),
		staleTime: 0,
	})
}

/** The address members of the server's shared instance join with, `null` when it shares none. */
export function localServerSharedAddressQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: localServerKeys.sharedAddress(instanceId),
		networkMode: 'always',
		queryFn: () => getLocalServerSharedAddress(instanceId),
	})
}
