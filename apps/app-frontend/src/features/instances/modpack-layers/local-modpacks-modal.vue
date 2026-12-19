<script setup lang="ts">
import {
	BoxesIcon,
	ChevronRightIcon,
	DownloadIcon,
	FolderOpenIcon,
	LeftArrowIcon,
	SpinnerIcon,
	TrashIcon,
} from '@modrinth/assets'
import {
	Admonition,
	Button,
	commonMessages,
	defineMessages,
	EmptyState,
	IconButton,
	injectNotificationManager,
	injectPopupNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { getAppLibErrorCode } from '@/features/local-servers/local-server'
import { toError } from '@/helpers/errors'
import { highlightInFolder } from '@/helpers/utils'
import {
	deleteLocalModpack,
	deleteLocalModpackRevision,
	exportLocalModpackFile,
} from '@/platform/app-lib/modpack-layers/commands'
import type {
	LocalModpackRevisionSummary,
	LocalModpackSummary,
} from '@/platform/app-lib/modpack-layers/types'
import { pickModpackSavePath } from '@/platform/dialogs'

import { modpackLayerErrorMessage } from './layer-plan'
import LocalModpackRevisions from './local-modpack-revisions.vue'
import { MODPACK_LAYER_ERROR_CODES } from './modpack-layer'
import {
	localModpackKeys,
	localModpackRevisionsQueryOptions,
	localModpacksQueryOptions,
	modpackLayerKeys,
} from './queries'

const { formatMessage } = useVIntl()
const { handleError, addNotification } = injectNotificationManager()
const popupNotificationManager = injectPopupNotificationManager()
const queryClient = useQueryClient()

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
	showRevisions: {
		id: 'app.modpack-layers.local-modpacks.show-revisions',
		defaultMessage: 'Show revisions of {name}',
	},
	hideRevisions: {
		id: 'app.modpack-layers.local-modpacks.hide-revisions',
		defaultMessage: 'Hide revisions of {name}',
	},
	exportFile: {
		id: 'app.modpack-layers.local-modpacks.export-file',
		defaultMessage: 'Export file…',
	},
	deleteModpack: {
		id: 'app.modpack-layers.local-modpacks.delete-modpack',
		defaultMessage: 'Delete modpack',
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
	deletePackHeader: {
		id: 'app.modpack-layers.local-modpacks.delete.pack-header',
		defaultMessage: 'Delete {name}?',
	},
	deleteRevisionHeader: {
		id: 'app.modpack-layers.local-modpacks.delete.revision-header',
		defaultMessage: 'Delete revision {revision} of {name}?',
	},
	deletePackBody: {
		id: 'app.modpack-layers.local-modpacks.delete.pack-body',
		defaultMessage: '{name} and all of its revisions will be deleted.',
	},
	deleteSoleRevisionBody: {
		id: 'app.modpack-layers.local-modpacks.delete.sole-revision-body',
		defaultMessage:
			'Revision {revision} is the only revision of {name}, so the whole modpack will be deleted.',
	},
	deleteRevisionBody: {
		id: 'app.modpack-layers.local-modpacks.delete.revision-body',
		defaultMessage: 'Revision {revision} ({version}) of {name} will be deleted.',
	},
	usersHeading: {
		id: 'app.modpack-layers.local-modpacks.delete.users-heading',
		defaultMessage:
			'{count, plural, one {It is removed from this instance:} other {It is removed from these instances:}}',
	},
	usersRemoval: {
		id: 'app.modpack-layers.local-modpacks.delete.users-removal',
		defaultMessage:
			'The modpack and the files only it provides are deleted from each instance. Files another modpack also provides switch to that modpack’s version.',
	},
	noUsers: {
		id: 'app.modpack-layers.local-modpacks.delete.no-users',
		defaultMessage: 'No instance uses it, so no instance changes.',
	},
	userRevision: {
		id: 'app.modpack-layers.local-modpacks.delete.user-revision',
		defaultMessage: 'Revision {revision}',
	},
	deleting: {
		id: 'app.modpack-layers.local-modpacks.delete.deleting',
		defaultMessage: 'Removing the modpack from its instances. This can take a while.',
	},
	runningHeader: {
		id: 'app.modpack-layers.local-modpacks.delete.running-header',
		defaultMessage: 'Stop these instances first',
	},
	deleteButton: {
		id: 'app.modpack-layers.local-modpacks.delete.button',
		defaultMessage: 'Delete',
	},
	deletedPack: {
		id: 'app.modpack-layers.local-modpacks.delete.deleted-pack',
		defaultMessage: 'Deleted {name}',
	},
	deletedRevision: {
		id: 'app.modpack-layers.local-modpacks.delete.deleted-revision',
		defaultMessage: 'Deleted revision {revision} of {name}',
	},
})

const INVALID_FILE_NAME_CHARACTERS = /[<>:"/\\|?*]/g

type Stage = 'list' | 'confirm'

/** What a confirmation deletes: one revision, or the whole pack when `revision` is `null`. */
interface PendingDelete {
	pack: LocalModpackSummary
	revision: LocalModpackRevisionSummary | null
	/** Every revision of the pack, fetched when the confirmation opened. */
	revisions: LocalModpackRevisionSummary[]
}

const modal = ref<InstanceType<typeof NewModal>>()
const isOpen = ref(false)
const stage = ref<Stage>('list')
const expandedIds = ref<string[]>([])
const exporting = ref<{ packId: string; revision: number | null } | null>(null)
const preparingDeleteId = ref<string | null>(null)
const pendingDelete = ref<PendingDelete | null>(null)
const submitting = ref(false)
const runningError = ref<string | null>(null)
/** Shown when the backend refused or only partly did the last confirmed deletion. */
const deleteNotice = ref<{ code: string; detail: string | null } | null>(null)

const localModpacksQuery = useQuery(
	computed(() => ({ ...localModpacksQueryOptions(), enabled: isOpen.value })),
)
const localModpacks = computed(() => localModpacksQuery.data.value ?? [])

const busy = computed(
	() => exporting.value !== null || preparingDeleteId.value !== null || submitting.value,
)

const deletesWholePack = computed(() => {
	const target = pendingDelete.value
	if (!target) return false
	return target.revision === null || target.revisions.length <= 1
})

const affectedUsers = computed(() => {
	const target = pendingDelete.value
	if (!target) return []
	const revisions = deletesWholePack.value
		? target.revisions
		: target.revisions.filter((entry) => entry.revision === target.revision?.revision)
	return revisions
		.flatMap((entry) => entry.usedBy.map((user) => ({ ...user, revision: entry.revision })))
		.sort((a, b) => a.instanceName.localeCompare(b.instanceName) || a.revision - b.revision)
})

const deleteNoticeMessage = computed(() => {
	const descriptor = modpackLayerErrorMessage(deleteNotice.value?.code ?? null)
	return descriptor ? formatMessage(descriptor) : ''
})

const header = computed(() => {
	const target = pendingDelete.value
	if (stage.value !== 'confirm' || !target) return formatMessage(messages.header)
	if (target.revision === null) {
		return formatMessage(messages.deletePackHeader, { name: target.pack.name })
	}
	return formatMessage(messages.deleteRevisionHeader, {
		revision: target.revision.revision,
		name: target.pack.name,
	})
})

const deleteBody = computed(() => {
	const target = pendingDelete.value
	if (!target) return ''
	if (target.revision === null) {
		return formatMessage(messages.deletePackBody, { name: target.pack.name })
	}
	if (deletesWholePack.value) {
		return formatMessage(messages.deleteSoleRevisionBody, {
			revision: target.revision.revision,
			name: target.pack.name,
		})
	}
	return formatMessage(messages.deleteRevisionBody, {
		revision: target.revision.revision,
		version: target.revision.versionNumber,
		name: target.pack.name,
	})
})

function reset() {
	isOpen.value = false
	stage.value = 'list'
	expandedIds.value = []
	pendingDelete.value = null
	submitting.value = false
	runningError.value = null
	deleteNotice.value = null
}

/** Opens the list of modpacks kept by the app. */
function show() {
	isOpen.value = true
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

function toggleExpanded(packId: string) {
	expandedIds.value = expandedIds.value.includes(packId)
		? expandedIds.value.filter((id) => id !== packId)
		: [...expandedIds.value, packId]
}

async function exportFile(pack: LocalModpackSummary, revision?: number) {
	if (busy.value) return

	const fileName = `${pack.name} r${revision ?? pack.latestRevision}`.replace(
		INVALID_FILE_NAME_CHARACTERS,
		'_',
	)
	exporting.value = { packId: pack.id, revision: revision ?? null }
	try {
		const exportPath = await pickModpackSavePath(
			`${fileName}.mrpack`,
			formatMessage(messages.fileFilter),
		)
		if (!exportPath) return

		await exportLocalModpackFile(pack.id, exportPath, revision)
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
		exporting.value = null
	}
}

function fetchRevisions(packId: string): Promise<LocalModpackRevisionSummary[]> {
	return queryClient.fetchQuery({ ...localModpackRevisionsQueryOptions(packId), staleTime: 0 })
}

/** Refetches the revisions of an open confirmation so its list of affected instances is current. */
async function refreshPendingDelete(target: PendingDelete) {
	try {
		const revisions = await fetchRevisions(target.pack.id)
		if (pendingDelete.value !== target) return
		pendingDelete.value = {
			...target,
			revision: target.revision
				? (revisions.find((entry) => entry.revision === target.revision?.revision) ??
					target.revision)
				: null,
			revisions,
		}
	} catch (error) {
		handleError(toError(error))
	}
}

/**
 * Opens the confirmation for deleting a revision, or the whole pack without one. The revisions
 * are fetched again so the list of affected instances is current.
 */
async function askDelete(pack: LocalModpackSummary, revision: LocalModpackRevisionSummary | null) {
	if (busy.value) return

	preparingDeleteId.value = pack.id
	try {
		const revisions = await fetchRevisions(pack.id)
		if (!isOpen.value) return

		pendingDelete.value = {
			pack,
			revision: revision
				? (revisions.find((entry) => entry.revision === revision.revision) ?? revision)
				: null,
			revisions,
		}
		runningError.value = null
		deleteNotice.value = null
		stage.value = 'confirm'
	} catch (error) {
		handleError(toError(error))
	} finally {
		preparingDeleteId.value = null
	}
}

function cancelDelete() {
	if (submitting.value) return
	stage.value = 'list'
	pendingDelete.value = null
	runningError.value = null
	deleteNotice.value = null
}

async function confirmDelete() {
	const target = pendingDelete.value
	if (!target || submitting.value) return

	const confirmedInstanceIds = [...new Set(affectedUsers.value.map((user) => user.instanceId))]
	submitting.value = true
	runningError.value = null
	deleteNotice.value = null
	try {
		if (target.revision === null) {
			await deleteLocalModpack(target.pack.id, confirmedInstanceIds)
		} else {
			await deleteLocalModpackRevision(
				target.pack.id,
				target.revision.revision,
				confirmedInstanceIds,
			)
		}
		addNotification({
			type: 'success',
			title:
				target.revision === null
					? formatMessage(messages.deletedPack, { name: target.pack.name })
					: formatMessage(messages.deletedRevision, {
							revision: target.revision.revision,
							name: target.pack.name,
						}),
		})
		if (deletesWholePack.value) {
			expandedIds.value = expandedIds.value.filter((id) => id !== target.pack.id)
		}
		stage.value = 'list'
		pendingDelete.value = null
	} catch (error) {
		const code = getAppLibErrorCode(error)
		if (code === MODPACK_LAYER_ERROR_CODES.localModpackInUseRunning) {
			runningError.value = toError(error).message
		} else if (code === MODPACK_LAYER_ERROR_CODES.localModpackUsersChanged) {
			deleteNotice.value = { code, detail: null }
			await refreshPendingDelete(target)
		} else if (code === MODPACK_LAYER_ERROR_CODES.localModpackDeleteIncomplete) {
			deleteNotice.value = { code, detail: toError(error).message }
			await refreshPendingDelete(target)
		} else {
			handleError(toError(error))
		}
	} finally {
		submitting.value = false
		await Promise.all([
			queryClient.invalidateQueries({ queryKey: localModpackKeys.all }),
			queryClient.invalidateQueries({ queryKey: modpackLayerKeys.all }),
		])
	}
}

defineExpose({ show, hide })
</script>

<template>
	<NewModal
		ref="modal"
		:header="header"
		width="36rem"
		max-width="36rem"
		:disable-close="submitting"
		:on-hide="reset"
	>
		<div v-if="stage === 'confirm' && pendingDelete" class="flex flex-col gap-3">
			<p class="m-0 leading-normal text-primary">{{ deleteBody }}</p>
			<template v-if="affectedUsers.length > 0">
				<p class="m-0 leading-normal text-primary">
					{{ formatMessage(messages.usersHeading, { count: affectedUsers.length }) }}
				</p>
				<ul class="m-0 flex max-h-60 list-none flex-col gap-1 overflow-y-auto p-0">
					<li
						v-for="user in affectedUsers"
						:key="user.layerId"
						class="flex items-center justify-between gap-3 rounded-xl bg-surface-4 px-3 py-2"
					>
						<span class="truncate font-semibold text-contrast">{{ user.instanceName }}</span>
						<span class="shrink-0 text-sm text-secondary">
							{{ formatMessage(messages.userRevision, { revision: user.revision }) }}
						</span>
					</li>
				</ul>
				<p class="m-0 leading-normal text-secondary">
					{{ formatMessage(messages.usersRemoval) }}
				</p>
			</template>
			<p v-else class="m-0 leading-normal text-secondary">
				{{ formatMessage(messages.noUsers) }}
			</p>
			<Admonition
				v-if="runningError"
				type="critical"
				:header="formatMessage(messages.runningHeader)"
				:body="runningError"
			/>
			<Admonition
				v-if="deleteNotice?.detail"
				type="critical"
				:header="deleteNoticeMessage"
				:body="deleteNotice.detail"
			/>
			<Admonition v-else-if="deleteNotice" type="warning" :body="deleteNoticeMessage" />
			<div v-if="submitting" class="flex items-center gap-2 text-secondary">
				<SpinnerIcon class="size-5 shrink-0 animate-spin" />
				<span>{{ formatMessage(messages.deleting) }}</span>
			</div>
		</div>

		<div v-else class="flex flex-col gap-4">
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
					class="flex flex-col gap-2 rounded-2xl bg-surface-4 p-3"
				>
					<div class="flex items-center gap-3">
						<button
							type="button"
							class="flex min-w-0 flex-1 appearance-none items-center gap-3 border-0 bg-transparent p-0 text-left"
							:aria-expanded="expandedIds.includes(pack.id)"
							:aria-label="
								formatMessage(
									expandedIds.includes(pack.id) ? messages.hideRevisions : messages.showRevisions,
									{ name: pack.name },
								)
							"
							@click="toggleExpanded(pack.id)"
						>
							<ChevronRightIcon
								class="size-5 shrink-0 text-secondary transition-transform"
								:class="{ 'rotate-90': expandedIds.includes(pack.id) }"
								aria-hidden="true"
							/>
							<BoxesIcon class="size-6 shrink-0 text-secondary" aria-hidden="true" />
							<span class="flex min-w-0 flex-1 flex-col">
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
							</span>
						</button>
						<Button type="outlined" :disabled="busy" @click="exportFile(pack)">
							<SpinnerIcon
								v-if="exporting?.packId === pack.id && exporting.revision === null"
								class="animate-spin"
							/>
							<DownloadIcon v-else />
							{{ formatMessage(messages.exportFile) }}
						</Button>
						<IconButton
							v-tooltip="formatMessage(messages.deleteModpack)"
							type="outlined"
							color="red"
							:label="formatMessage(messages.deleteModpack)"
							:disabled="busy"
							@click="askDelete(pack, null)"
						>
							<SpinnerIcon v-if="preparingDeleteId === pack.id" class="animate-spin" />
							<TrashIcon v-else />
						</IconButton>
					</div>
					<LocalModpackRevisions
						v-if="expandedIds.includes(pack.id)"
						:local-modpack-id="pack.id"
						:exporting-revision="exporting?.packId === pack.id ? exporting.revision : null"
						:disabled="busy"
						@export="(revision) => exportFile(pack, revision.revision)"
						@delete="(revision) => askDelete(pack, revision)"
					/>
				</li>
			</ul>
		</div>

		<template #actions>
			<div v-if="stage === 'confirm'" class="flex justify-end gap-2">
				<Button type="outlined" :disabled="submitting" @click="cancelDelete">
					<LeftArrowIcon />
					{{ formatMessage(commonMessages.backButton) }}
				</Button>
				<Button type="colored" color="red" :disabled="submitting" @click="confirmDelete">
					<SpinnerIcon v-if="submitting" class="animate-spin" />
					<TrashIcon v-else />
					{{ formatMessage(messages.deleteButton) }}
				</Button>
			</div>
			<div v-else class="flex justify-end">
				<Button type="outlined" @click="hide">
					{{ formatMessage(commonMessages.closeButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
