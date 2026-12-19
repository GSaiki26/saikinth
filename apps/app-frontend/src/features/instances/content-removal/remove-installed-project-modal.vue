<script setup lang="ts">
import {
	ConfirmDeletionModal,
	type ContentItem,
	defineMessages,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { nextTick, ref, shallowRef } from 'vue'

import { useAppSettings } from '@/composables/use-app-settings.ts'
import { toError } from '@/helpers/errors'

import {
	type RemoveInstalledProjectRequest,
	useRemoveInstalledProject,
} from './use-remove-installed-project'

const { formatMessage } = useVIntl()
const { handleError, addNotification } = injectNotificationManager()
const appSettings = useAppSettings()
const { loadRemovableItems, removeItems } = useRemoveInstalledProject()

const messages = defineMessages({
	notRemovableTitle: {
		id: 'app.content-removal.not-removable.title',
		defaultMessage: 'Can’t remove this project here',
	},
	notRemovableText: {
		id: 'app.content-removal.not-removable.text',
		defaultMessage:
			'It is managed by a modpack, a shared instance, or pack syncing. Manage it from the instance’s Content tab.',
	},
})

const confirmModal = ref<InstanceType<typeof ConfirmDeletionModal>>()
/** Shallow so the confirmation's own request can recognise its items by identity. */
const pendingItems = shallowRef<ContentItem[]>([])
let settleConfirmation: ((confirmed: boolean) => void) | null = null

function settle(confirmed: boolean) {
	settleConfirmation?.(confirmed)
	settleConfirmation = null
}

async function confirmRemoval(items: ContentItem[], event?: MouseEvent) {
	if (appSettings.skipNonEssentialWarnings || event?.shiftKey) return true

	settle(false)
	pendingItems.value = items
	const confirmed = new Promise<boolean>((resolve) => {
		settleConfirmation = resolve
	})
	await nextTick()
	await confirmModal.value?.show()
	return confirmed
}

/**
 * Removes an installed project from an instance after the same confirmation the Content tab shows.
 * Resolves `true` once the files are gone; errors are reported here and resolve `false`.
 */
async function removeInstalledProject(request: RemoveInstalledProjectRequest) {
	let items: ContentItem[] = []
	try {
		items = await loadRemovableItems(request.instanceId, request.projectId)
		if (items.length === 0) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.notRemovableTitle),
				text: formatMessage(messages.notRemovableText),
			})
			return false
		}
		if (!(await confirmRemoval(items, request.event))) return false

		await removeItems({ instanceId: request.instanceId, items })
		return true
	} catch (error) {
		handleError(toError(error))
		return false
	} finally {
		if (pendingItems.value === items) pendingItems.value = []
	}
}

defineExpose({ removeInstalledProject })
</script>

<template>
	<ConfirmDeletionModal
		ref="confirmModal"
		:count="pendingItems.length"
		:item-type="pendingItems[0]?.project_type ?? 'project'"
		:backup-tip="pendingItems.map((item) => item.project?.title ?? item.file_name).join(', ')"
		@delete="settle(true)"
		@cancel="settle(false)"
	/>
</template>
