<script setup lang="ts">
import {
	commonMessages,
	ConfirmDeletionModal,
	ContentDependencyWarningModal,
	type ContentItem,
	type ContentTableItem,
	defineMessages,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { nextTick, ref, shallowRef } from 'vue'

import SyncedContentModal from '@/components/ui/instance/SyncedContentModal.vue'
import { useAppSettings } from '@/composables/use-app-settings.ts'
import { toError } from '@/helpers/errors'

import {
	disableableDependents,
	findRemovalDependents,
	type RemovalPlan,
	type RemoveInstalledProjectRequest,
	type SyncedRemovalChoice,
	useRemoveInstalledProject,
} from './use-remove-installed-project'

interface DependentsDecision {
	/** Whether to disable the dependents afterwards; `null` when the user cancelled. */
	choice: boolean | null
	dependents: ContentItem[]
}

interface DependencyWarningRows {
	items: ContentTableItem[]
	dependents: Array<{ item: ContentTableItem; dependencies: ContentTableItem[] }>
}

const { formatMessage } = useVIntl()
const { handleError, addNotification } = injectNotificationManager()
const appSettings = useAppSettings()
const { loadRemovalPlan, removeItems } = useRemoveInstalledProject()

const messages = defineMessages({
	notRemovableTitle: {
		id: 'app.content-removal.not-removable.title',
		defaultMessage: 'Can’t remove this project here',
	},
	notRemovableText: {
		id: 'app.content-removal.not-removable.text-v2',
		defaultMessage:
			'It is managed by a modpack or a shared instance. Manage it from the instance’s Content tab.',
	},
})

const confirmModal = ref<InstanceType<typeof ConfirmDeletionModal>>()
const dependencyModal = ref<InstanceType<typeof ContentDependencyWarningModal>>()
const syncedModal = ref<InstanceType<typeof SyncedContentModal>>()
/** Shallow so the confirmation's own request can recognise its items by identity. */
const pendingItems = shallowRef<ContentItem[]>([])
const dependencyRows = shallowRef<DependencyWarningRows>({ items: [], dependents: [] })
let settleConfirmation: ((confirmed: boolean) => void) | null = null
let settleDependencyWarning: ((disableDependents: boolean | null) => void) | null = null

function settle(confirmed: boolean) {
	settleConfirmation?.(confirmed)
	settleConfirmation = null
}

function settleDependency(disableDependents: boolean | null) {
	settleDependencyWarning?.(disableDependents)
	settleDependencyWarning = null
}

function toRow(item: ContentItem): ContentTableItem {
	return {
		id: item.id,
		project: item.project ?? {
			id: item.id,
			slug: null,
			title: item.embedded_metadata?.name ?? item.file_name.replace('.disabled', ''),
			icon_url: item.embedded_metadata?.icon_url ?? null,
		},
		projectType: item.project_type,
		version: item.version ?? {
			id: item.id,
			version_number: item.embedded_metadata?.version ?? formatMessage(commonMessages.unknownLabel),
			file_name: item.file_name,
		},
		owner: item.owner,
	}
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
 * Shows the Content tab's dependency warning when other content requires the removed files.
 * Resolves the "disable dependents" choice, `false` when nothing depends on them, or `null` when
 * the user cancels. A failed version lookup is reported and skips the warning, like the Content tab.
 */
async function confirmDependents(plan: RemovalPlan): Promise<DependentsDecision> {
	const dependents = await findRemovalDependents(plan).catch((error: unknown) => {
		handleError(toError(error))
		return []
	})
	if (dependents.length === 0) return { choice: false, dependents: [] }

	settleDependency(null)
	pendingItems.value = plan.items
	dependencyRows.value = {
		items: plan.items.map(toRow),
		dependents: dependents.map((dependent) => ({
			item: toRow(dependent.item),
			dependencies: dependent.dependencies.map(toRow),
		})),
	}
	const choice = new Promise<boolean | null>((resolve) => {
		settleDependencyWarning = resolve
	})
	await nextTick()
	await dependencyModal.value?.show()
	return { choice: await choice, dependents: dependents.map((dependent) => dependent.item) }
}

/** Asks where synced packs are deleted, like the Content tab; `null` when cancelled. */
async function confirmSynced(items: ContentItem[]): Promise<SyncedRemovalChoice | null> {
	const choice = await syncedModal.value?.confirmDelete(items, true)
	return choice === 'here' || choice === 'all' ? choice : null
}

/**
 * Removes an installed project from an instance after the same confirmations the Content tab
 * shows: the dependency warning, the synced-pack choice, then the deletion confirmation when
 * neither applied. Resolves `true` once the files are gone; errors are reported here and resolve
 * `false`.
 */
async function removeInstalledProject(request: RemoveInstalledProjectRequest) {
	let items: ContentItem[] = []
	try {
		const plan = await loadRemovalPlan(request.instanceId, request.projectId)
		items = plan.items
		if (items.length === 0) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.notRemovableTitle),
				text: formatMessage(messages.notRemovableText),
			})
			return false
		}

		const { choice: disableDependents, dependents } = await confirmDependents(plan)
		if (disableDependents === null) return false

		const hasSynced = items.some((item) => item.synced_pack)
		const syncedChoice = hasSynced ? await confirmSynced(items) : undefined
		if (syncedChoice === null) return false
		if (!hasSynced && dependents.length === 0 && !(await confirmRemoval(items, request.event))) {
			return false
		}

		const { disableError } = await removeItems({
			instanceId: request.instanceId,
			items,
			syncedChoice,
			disableAfter: disableDependents ? disableableDependents(plan.instance, dependents) : [],
		})
		if (disableError) handleError(toError(disableError))
		return true
	} catch (error) {
		handleError(toError(error))
		return false
	} finally {
		if (pendingItems.value === items) {
			pendingItems.value = []
			dependencyRows.value = { items: [], dependents: [] }
		}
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
	<ContentDependencyWarningModal
		ref="dependencyModal"
		:items="dependencyRows.items"
		:dependents="dependencyRows.dependents"
		:item-type="pendingItems[0]?.project_type ?? 'project'"
		:backup-tip="pendingItems.map((item) => item.project?.title ?? item.file_name).join(', ')"
		@delete="settleDependency"
		@cancel="settleDependency(null)"
	/>
	<SyncedContentModal ref="syncedModal" />
</template>
