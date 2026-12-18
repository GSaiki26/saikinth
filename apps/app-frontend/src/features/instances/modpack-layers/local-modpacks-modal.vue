<script setup lang="ts">
import { BoxesIcon, DownloadIcon, FolderOpenIcon, SpinnerIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	EmptyState,
	injectNotificationManager,
	injectPopupNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { toError } from '@/helpers/errors'
import { highlightInFolder } from '@/helpers/utils'
import { exportLocalModpackFile } from '@/platform/app-lib/modpack-layers/commands'
import type { LocalModpackSummary } from '@/platform/app-lib/modpack-layers/types'
import { pickModpackSavePath } from '@/platform/dialogs'

import { localModpacksQueryOptions } from './queries'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const popupNotificationManager = injectPopupNotificationManager()

const messages = defineMessages({
	header: {
		id: 'app.modpack-layers.local-modpacks.header',
		defaultMessage: 'Your modpacks',
	},
	description: {
		id: 'app.modpack-layers.local-modpacks.description',
		defaultMessage:
			'Modpacks published from your instances. Instances that import one follow its new revisions.',
	},
	empty: {
		id: 'app.modpack-layers.local-modpacks.empty',
		defaultMessage: 'No modpacks yet',
	},
	emptyHint: {
		id: 'app.modpack-layers.local-modpacks.empty-hint',
		defaultMessage: 'Use "Export to modpack…" on an instance and publish it as a followable pack.',
	},
	details: {
		id: 'app.modpack-layers.local-modpacks.details',
		defaultMessage: '{gameVersion} {loader} · revision {revision}',
	},
	exportFile: {
		id: 'app.modpack-layers.local-modpacks.export-file',
		defaultMessage: 'Export file…',
	},
	fileFilter: {
		id: 'app.modpack-layers.local-modpacks.file-filter',
		defaultMessage: 'Modrinth modpack',
	},
	exportComplete: {
		id: 'app.modpack-layers.local-modpacks.export-complete',
		defaultMessage: 'Export complete',
	},
	exportCompleteDescription: {
		id: 'app.modpack-layers.local-modpacks.export-complete-description',
		defaultMessage: '{name} was exported. This copy is not followed.',
	},
})

const INVALID_FILE_NAME_CHARACTERS = /[<>:"/\\|?*]/g

const modal = ref<InstanceType<typeof NewModal>>()
const isOpen = ref(false)
const exportingId = ref<string | null>(null)

const localModpacksQuery = useQuery(
	computed(() => ({ ...localModpacksQueryOptions(), enabled: isOpen.value })),
)
const localModpacks = computed(() => localModpacksQuery.data.value ?? [])

/** Opens the list of modpacks kept by the app. */
function show() {
	isOpen.value = true
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

async function exportFile(pack: LocalModpackSummary) {
	if (exportingId.value) return

	const fileName = `${pack.name} r${pack.latestRevision}`.replace(INVALID_FILE_NAME_CHARACTERS, '_')
	exportingId.value = pack.id
	try {
		const exportPath = await pickModpackSavePath(
			`${fileName}.mrpack`,
			formatMessage(messages.fileFilter),
		)
		if (!exportPath) return

		await exportLocalModpackFile(pack.id, exportPath)
		popupNotificationManager.addPopupNotification({
			contentType: 'standard',
			title: formatMessage(messages.exportComplete),
			text: formatMessage(messages.exportCompleteDescription, {
				name: exportPath.split(/[\\/]/).pop() ?? exportPath,
			}),
			type: 'success',
			buttons: [
				{
					label: formatMessage(commonMessages.openInFolderButton),
					icon: FolderOpenIcon,
					action: () => highlightInFolder(exportPath).catch(handleError),
				},
			],
		})
	} catch (error) {
		handleError(toError(error))
	} finally {
		exportingId.value = null
	}
}

defineExpose({ show, hide })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="36rem"
		max-width="36rem"
		:on-hide="() => (isOpen = false)"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 leading-normal text-secondary">{{ formatMessage(messages.description) }}</p>
			<div v-if="localModpacksQuery.isLoading.value" class="flex justify-center p-4">
				<SpinnerIcon class="size-6 animate-spin text-secondary" />
			</div>
			<EmptyState v-else-if="localModpacks.length === 0" type="empty-inbox">
				<template #heading>{{ formatMessage(messages.empty) }}</template>
				<template #description>{{ formatMessage(messages.emptyHint) }}</template>
			</EmptyState>
			<ul v-else class="m-0 flex max-h-96 list-none flex-col gap-2 overflow-y-auto p-0">
				<li
					v-for="pack in localModpacks"
					:key="pack.id"
					class="flex items-center gap-3 rounded-2xl bg-surface-4 p-3"
				>
					<BoxesIcon class="size-6 shrink-0 text-secondary" aria-hidden="true" />
					<div class="flex min-w-0 flex-1 flex-col">
						<span class="truncate font-semibold text-contrast">{{ pack.name }}</span>
						<span class="truncate text-sm text-secondary">
							{{
								formatMessage(messages.details, {
									gameVersion: pack.gameVersion,
									loader: pack.loader,
									revision: pack.latestRevision,
								})
							}}
						</span>
					</div>
					<Button type="outlined" :disabled="exportingId !== null" @click="exportFile(pack)">
						<SpinnerIcon v-if="exportingId === pack.id" class="animate-spin" />
						<DownloadIcon v-else />
						{{ formatMessage(messages.exportFile) }}
					</Button>
				</li>
			</ul>
		</div>

		<template #actions>
			<div class="flex justify-end">
				<Button type="outlined" @click="hide">
					{{ formatMessage(commonMessages.closeButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
