import { useMutation, useQueryClient } from '@tanstack/vue-query'

import { setLocalServerProperties } from '@/platform/app-lib/local-servers/commands'
import type { ServerProperties, ServerProperty } from '@/platform/app-lib/local-servers/types'

import { localServerKeys } from './queries'

export interface SaveLocalServerPropertiesInput {
	instanceId: string
	properties: ServerProperty[]
}

/**
 * Saves the full `server.properties` list and stores the written list in the properties query, so
 * every settings tab that edits the file sees the result. Callers add their own `onSuccess` and
 * `onError` handling through `mutate` options.
 */
export function useSaveLocalServerProperties() {
	const queryClient = useQueryClient()
	return useMutation({
		mutationFn: ({ instanceId, properties }: SaveLocalServerPropertiesInput) =>
			setLocalServerProperties(instanceId, properties),
		onSuccess: (result, { instanceId }) => {
			queryClient.setQueryData<ServerProperties>(localServerKeys.properties(instanceId), {
				exists: true,
				properties: result.properties,
			})
		},
	})
}
