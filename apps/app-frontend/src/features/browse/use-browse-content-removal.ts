import { SpinnerIcon, TrashIcon } from '@modrinth/assets'
import type { BrowseHit, CardAction } from '@modrinth/ui'
import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import type { Ref } from 'vue'
import { computed, ref, watch } from 'vue'

import { removableProjectIdsQueryOptions } from '@/features/instances/content-removal/queries'
import { instanceKeys } from '@/features/instances/queries'
import { toError } from '@/helpers/errors'
import { injectContentInstall } from '@/providers/content-install'

const messages = defineMessages({
	removeFromInstance: {
		id: 'app.browse.remove-from-instance',
		defaultMessage: 'Remove from instance',
	},
})

export interface BrowseContentRemovalOptions {
	/** Instance whose installed projects can be removed from Browse, or an empty string. */
	instanceId: Readonly<Ref<string>>
}

/**
 * Trash button beside "Installed" on Browse cards of an instance target. Removing goes through the
 * same flow as the install modal; the installed ids refresh once the files are gone.
 */
export function useBrowseContentRemoval({ instanceId }: BrowseContentRemovalOptions) {
	const { formatMessage } = useVIntl()
	const { handleError } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { removeInstalledProject } = injectContentInstall()

	const removingProjectIds = ref(new Set<string>())
	const removableProjectIdsQuery = useQuery(
		computed(() => ({
			...removableProjectIdsQueryOptions(queryClient, instanceId.value),
			enabled: !!instanceId.value,
		})),
	)
	watch(removableProjectIdsQuery.error, (error) => {
		if (error) handleError(toError(error))
	})

	async function remove(projectId: string, event?: MouseEvent) {
		const targetInstanceId = instanceId.value
		if (!targetInstanceId || removingProjectIds.value.has(projectId)) return

		removingProjectIds.value = new Set([...removingProjectIds.value, projectId])
		try {
			await removeInstalledProject({ instanceId: targetInstanceId, projectId, event })
		} finally {
			const next = new Set(removingProjectIds.value)
			next.delete(projectId)
			removingProjectIds.value = next
		}
	}

	/** Refreshes which projects can be removed after something was installed. */
	function invalidate() {
		if (!instanceId.value) return
		void queryClient.invalidateQueries({ queryKey: instanceKeys.content(instanceId.value) })
	}

	/** The remove action for a hit shown as installed, if its files can be removed. */
	function actionsFor(hit: BrowseHit, installed: boolean): CardAction[] {
		if (!instanceId.value || !installed) return []
		const removing = removingProjectIds.value.has(hit.project_id)
		if (!removing && !removableProjectIdsQuery.data.value?.has(hit.project_id)) return []
		const label = formatMessage(messages.removeFromInstance)
		return [
			{
				key: 'remove',
				label,
				icon: removing ? SpinnerIcon : TrashIcon,
				iconClass: removing ? 'animate-spin' : undefined,
				disabled: removing,
				type: 'transparent',
				circular: true,
				tooltip: label,
				onClick: (event) => remove(hit.project_id, event),
			},
		]
	}

	return { actionsFor, invalidate }
}
