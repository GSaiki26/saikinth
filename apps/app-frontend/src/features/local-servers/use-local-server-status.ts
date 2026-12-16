import { useQuery } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import type { LocalServerState } from '@/platform/app-lib/local-servers/types'

import { isLocalServerActive } from './local-server'
import { localServerStatusQueryOptions } from './queries'

/**
 * Live status of one local server. `state` defaults to `stopped` until the first fetch and while
 * `enabled` is false, so it is safe to call for client instances with `enabled = false`.
 */
export function useLocalServerStatus(
	instanceId: MaybeRefOrGetter<string>,
	enabled: MaybeRefOrGetter<boolean>,
) {
	const query = useQuery(
		computed(() => ({
			...localServerStatusQueryOptions(toValue(instanceId)),
			enabled: toValue(enabled) && !!toValue(instanceId),
		})),
	)

	const state = computed<LocalServerState>(() => query.data.value?.state ?? 'stopped')
	const exitCode = computed(() => query.data.value?.exit_code ?? null)
	const active = computed(() => toValue(enabled) && isLocalServerActive(state.value))

	return { query, state, exitCode, active }
}
