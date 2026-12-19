<script setup>
import { BoxesIcon, FolderOpenIcon, SpinnerIcon, UploadIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	Combobox,
	commonMessages,
	defineMessages,
	FileTreeSelect,
	injectNotificationManager,
	injectPopupNotificationManager,
	Input,
	NewModal,
	Textarea,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { save } from '@tauri-apps/plugin-dialog'
import { computed, ref, shallowRef } from 'vue'

import { PackageIcon } from '@/assets/icons'
import { injectInstanceActions } from '@/features/instances/instance-actions/context'
import {
	localModpackKeys,
	localModpacksQueryOptions,
	modpackLayerKeys,
} from '@/features/instances/modpack-layers/queries'
import { toError } from '@/helpers/errors'
import { export_instance_mrpack, get_pack_export_candidates } from '@/helpers/instance'
import { highlightInFolder } from '@/helpers/utils'
import {
	getLocalModpackLastSelection,
	publishLocalModpack,
} from '@/platform/app-lib/modpack-layers/commands'

const { handleError, addNotification } = injectNotificationManager()
const queryClient = useQueryClient()
const { openLocalModpacks } = injectInstanceActions()
const popupNotificationManager = injectPopupNotificationManager()
const { formatMessage } = useVIntl()

const messages = defineMessages({
	header: { id: 'app.export-modal.header', defaultMessage: 'Export modpack' },
	modpackNameLabel: { id: 'app.export-modal.modpack-name-label', defaultMessage: 'Modpack name' },
	modpackNamePlaceholder: {
		id: 'app.export-modal.modpack-name-placeholder',
		defaultMessage: 'Modpack name',
	},
	versionNumberLabel: {
		id: 'app.export-modal.version-number-label',
		defaultMessage: 'Version number',
	},
	versionNumberPlaceholder: {
		id: 'app.export-modal.version-number-placeholder',
		defaultMessage: '1.0.0',
	},
	descriptionPlaceholder: {
		id: 'app.export-modal.description-placeholder',
		defaultMessage: 'Enter modpack description...',
	},
	exportButton: { id: 'app.export-modal.export-button-v2', defaultMessage: 'Export file' },
	publishButton: {
		id: 'app.export-modal.publish-button',
		defaultMessage: 'Publish as followable pack',
	},
	publishHint: {
		id: 'app.export-modal.publish-hint',
		defaultMessage:
			'Publishing keeps the modpack in Saikinth, so instances that import it can follow its new revisions. An exported file is a one-off copy.',
	},
	publishTargetLabel: {
		id: 'app.export-modal.publish-target-label',
		defaultMessage: 'Publish to',
	},
	publishTargetNew: {
		id: 'app.export-modal.publish-target-new',
		defaultMessage: 'New pack',
	},
	publishTargetRevision: {
		id: 'app.export-modal.publish-target-revision',
		defaultMessage: 'Publish new revision of {name}',
	},
	publishComplete: {
		id: 'app.export-modal.publish-complete',
		defaultMessage: 'Published {name} revision {revision}',
	},
	publishCompleteDescription: {
		id: 'app.export-modal.publish-complete-description',
		defaultMessage: 'Instances following this modpack will see an update available.',
	},
	descriptionHint: {
		id: 'app.export-modal.description-hint',
		defaultMessage: 'Only included in exported files, not in published packs.',
	},
	yourModpacksButton: {
		id: 'app.export-modal.your-modpacks',
		defaultMessage: 'Your modpacks',
	},
	exportComplete: {
		id: 'app.export-modal.export-complete',
		defaultMessage: 'Export complete',
	},
	exportCompleteDescription: {
		id: 'app.export-modal.export-complete-description',
		defaultMessage: '{name} was exported successfully.',
	},
})

const props = defineProps({
	instance: {
		type: Object,
		required: true,
	},
})

defineExpose({
	show: () => {
		resetExportState()
		isOpen.value = true
		exportModal.value.show()
		filesLoaded = initFiles().catch(handleError)
	},
})

const NEW_PACK_TARGET = 'new'

const exportModal = ref(null)
const isOpen = ref(false)
const publishing = ref(false)
const publishTarget = ref(NEW_PACK_TARGET)
const nameInput = ref(props.instance.name)
const exportDescription = ref('')
const versionInput = ref('1.0.0')
const files = shallowRef([])
const includedFilePaths = ref([])
const excludedFilePaths = ref([])
const fileTreeKey = ref(0)
const filesLoadId = ref(0)
const directoryEntries = new Map()
const currentDirectory = ref('')
let filesLoaded = Promise.resolve()
let selectionRequest = 0
let selectionEdits = 0

async function initFiles() {
	const loadId = ++filesLoadId.value
	const exportCandidates = await get_pack_export_candidates(props.instance.id)
	if (loadId !== filesLoadId.value) return

	files.value = exportCandidates
	directoryEntries.set('', exportCandidates)
	currentDirectory.value = ''
	includedFilePaths.value = files.value
		.filter((file) => !file.disabled && file.defaultSelected)
		.map((file) => file.path)
}

const localModpacksQuery = useQuery(
	computed(() => ({ ...localModpacksQueryOptions(), enabled: isOpen.value })),
)
const instancePacks = computed(() =>
	(localModpacksQuery.data.value ?? []).filter(
		(pack) => pack.sourceInstanceId === props.instance.id || pack.sourceInstanceId === null,
	),
)
const publishTargetOptions = computed(() => [
	{ value: NEW_PACK_TARGET, label: formatMessage(messages.publishTargetNew) },
	...instancePacks.value.map((pack) => ({
		value: pack.id,
		label: formatMessage(messages.publishTargetRevision, { name: pack.name }),
		subLabel: `r${pack.latestRevision}`,
	})),
])

function selectPublishTarget(target) {
	if (target === publishTarget.value) return
	publishTarget.value = target
	selectionRequest += 1
	const pack = instancePacks.value.find((entry) => entry.id === target)
	if (pack) {
		nameInput.value = pack.name
		void preselectLastSelection(pack.id)
	}
}

function updateIncludedPaths(paths) {
	selectionEdits += 1
	includedFilePaths.value = paths
}

function updateExcludedPaths(paths) {
	selectionEdits += 1
	excludedFilePaths.value = paths
}

/**
 * Preselects the files a pack was last published with, once the default selection is loaded.
 * Paths that are no longer export candidates are dropped. Skipped when the pack has no saved
 * selection, another target was picked, or the user changed the selection meanwhile.
 */
async function preselectLastSelection(localModpackId) {
	const request = selectionRequest
	const edits = selectionEdits
	const isCurrent = () => request === selectionRequest && edits === selectionEdits
	try {
		const [selection] = await Promise.all([
			getLocalModpackLastSelection(localModpackId),
			filesLoaded,
		])
		if (!selection || !isCurrent()) return

		const candidates = await loadCandidatesFor([...selection.included, ...selection.excluded])
		if (!isCurrent()) return

		includedFilePaths.value = selection.included.filter((path) => {
			const candidate = candidates.get(normalizeExportPath(path))
			return candidate !== undefined && !candidate.disabled
		})
		excludedFilePaths.value = selection.excluded.filter((path) =>
			candidates.has(normalizeExportPath(path)),
		)
	} catch (error) {
		handleError(toError(error))
	}
}

/** The export candidates of every folder containing one of `paths`, by normalized path. */
async function loadCandidatesFor(paths) {
	const parents = new Set(
		paths.map((path) => normalizeExportPath(path).split('/').slice(0, -1).join('/')),
	)
	const listings = await Promise.all([...parents].map(loadDirectoryCandidates))
	const candidates = new Map()
	for (const entry of listings.flat()) candidates.set(normalizeExportPath(entry.path), entry)
	return candidates
}

/** A folder's export candidates, cached like navigation. A folder that is gone has none. */
async function loadDirectoryCandidates(path) {
	const cachedEntries = directoryEntries.get(path)
	if (cachedEntries) return cachedEntries

	const loadId = filesLoadId.value
	try {
		const entries = await get_pack_export_candidates(props.instance.id, path || undefined)
		if (loadId === filesLoadId.value) directoryEntries.set(path, entries)
		return entries
	} catch {
		return []
	}
}

async function publishPack() {
	if (publishing.value) return

	const localModpackId = publishTarget.value === NEW_PACK_TARGET ? undefined : publishTarget.value
	publishing.value = true
	try {
		const published = await publishLocalModpack({
			instanceId: props.instance.id,
			localModpackId,
			name: nameInput.value,
			versionNumber: versionInput.value,
			included: includedFilePaths.value,
			excluded: excludedFilePaths.value,
		})
		exportModal.value.hide()
		addNotification({
			type: 'success',
			title: formatMessage(messages.publishComplete, {
				name: nameInput.value,
				revision: published.revision,
			}),
			text: formatMessage(messages.publishCompleteDescription),
		})
		await Promise.all([
			queryClient.invalidateQueries({ queryKey: localModpackKeys.all }),
			queryClient.invalidateQueries({ queryKey: modpackLayerKeys.all }),
		])
	} catch (error) {
		handleError(toError(error))
	} finally {
		publishing.value = false
	}
}

const INVALID_FILE_NAME_CHARACTERS = /[<>:"/\\|?*]/g

const exportPack = async () => {
	const fileName = `${nameInput.value} ${versionInput.value}`.replace(
		INVALID_FILE_NAME_CHARACTERS,
		'_',
	)
	const outputPath = await save({
		defaultPath: `${fileName}.mrpack`,
		filters: [
			{
				name: 'Modrinth Modpack',
				extensions: ['mrpack'],
			},
		],
	})

	if (outputPath) {
		exportModal.value.hide()

		try {
			await export_instance_mrpack(
				props.instance.id,
				outputPath,
				includedFilePaths.value,
				excludedFilePaths.value,
				versionInput.value,
				exportDescription.value,
				nameInput.value,
			)

			const fileName = outputPath.split(/[\\/]/).pop() ?? outputPath
			popupNotificationManager.addPopupNotification({
				title: formatMessage(messages.exportComplete),
				text: formatMessage(messages.exportCompleteDescription, { name: fileName }),
				type: 'success',
				buttons: [
					{
						label: formatMessage(commonMessages.openInFolderButton),
						icon: FolderOpenIcon,
						action: () => highlightInFolder(outputPath).catch(handleError),
					},
				],
			})
		} catch (error) {
			handleError(error)
		}
	}
}

function resetExportState() {
	selectionRequest += 1
	publishTarget.value = NEW_PACK_TARGET
	publishing.value = false
	nameInput.value = props.instance.name
	exportDescription.value = ''
	versionInput.value = '1.0.0'
	files.value = []
	includedFilePaths.value = []
	excludedFilePaths.value = []
	fileTreeKey.value += 1
	directoryEntries.clear()
	currentDirectory.value = ''
}

async function loadExportDirectory(path) {
	const normalizedPath = normalizeExportPath(path)
	currentDirectory.value = normalizedPath

	const cachedEntries = directoryEntries.get(normalizedPath)
	if (cachedEntries) {
		files.value = cachedEntries
		return
	}

	const loadId = filesLoadId.value
	files.value = []

	try {
		const childItems = await get_pack_export_candidates(
			props.instance.id,
			normalizedPath || undefined,
		)
		if (loadId !== filesLoadId.value) return

		directoryEntries.set(normalizedPath, childItems)
		if (currentDirectory.value === normalizedPath) {
			files.value = childItems
		}
	} catch {
		if (currentDirectory.value === normalizedPath) files.value = []
	}
}

function normalizeExportPath(path) {
	return path.replaceAll('\\', '/').split('/').filter(Boolean).join('/')
}
</script>

<template>
	<NewModal
		ref="exportModal"
		:header="formatMessage(messages.header)"
		scrollable
		width="46rem"
		max-width="calc(100vw - 2rem)"
		:on-hide="() => (isOpen = false)"
	>
		<div class="flex flex-col gap-4">
			<div class="grid grid-cols-2 gap-4">
				<div class="labeled_input w-full">
					<p class="text-contrast font-semibold">{{ formatMessage(messages.modpackNameLabel) }}</p>
					<Input
						v-model="nameInput"
						type="text"
						:placeholder="formatMessage(messages.modpackNamePlaceholder)"
						clearable
						wrapper-class="w-full"
					/>
				</div>
				<div class="labeled_input w-full">
					<p class="text-contrast font-semibold">
						{{ formatMessage(messages.versionNumberLabel) }}
					</p>
					<Input
						v-model="versionInput"
						type="text"
						:placeholder="formatMessage(messages.versionNumberPlaceholder)"
						clearable
						wrapper-class="w-full"
					/>
				</div>
			</div>
			<div v-if="instancePacks.length > 0" class="flex flex-col gap-2 min-w-0">
				<p class="m-0 text-contrast font-semibold">
					{{ formatMessage(messages.publishTargetLabel) }}
				</p>
				<Combobox
					:model-value="publishTarget"
					:options="publishTargetOptions"
					@update:model-value="selectPublishTarget"
				/>
			</div>
			<div class="flex flex-col gap-2 min-w-0">
				<p class="m-0 text-contrast font-semibold">
					{{ formatMessage(commonMessages.descriptionLabel) }}
				</p>
				<Textarea
					v-model="exportDescription"
					:placeholder="formatMessage(messages.descriptionPlaceholder)"
					wrapper-class="w-full"
				/>
				<p class="m-0 text-sm text-secondary">{{ formatMessage(messages.descriptionHint) }}</p>
			</div>
			<FileTreeSelect
				:key="fileTreeKey"
				:model-value="includedFilePaths"
				:excluded-paths="excludedFilePaths"
				class="min-w-0"
				:items="files"
				lazy
				no-shadow
				@update:model-value="updateIncludedPaths"
				@update:excluded-paths="updateExcludedPaths"
				@navigate="loadExportDirectory"
			/>
			<p class="m-0 text-sm leading-normal text-secondary">
				{{ formatMessage(messages.publishHint) }}
			</p>
		</div>
		<template #actions>
			<div class="flex flex-wrap items-center justify-between gap-2">
				<Button type="quiet" :disabled="publishing" @click="openLocalModpacks()">
					<BoxesIcon />
					{{ formatMessage(messages.yourModpacksButton) }}
				</Button>
				<div class="flex flex-wrap items-center justify-end gap-2">
					<Button type="outlined" :disabled="publishing" @click="exportModal.hide">
						<XIcon />
						{{ formatMessage(commonMessages.cancelButton) }}
					</Button>
					<Button type="outlined" color="brand" :disabled="publishing" @click="publishPack">
						<SpinnerIcon v-if="publishing" class="animate-spin" />
						<UploadIcon v-else />
						{{ formatMessage(messages.publishButton) }}
					</Button>
					<Button type="colored" color="brand" :disabled="publishing" @click="exportPack">
						<PackageIcon />
						{{ formatMessage(messages.exportButton) }}
					</Button>
				</div>
			</div>
		</template>
	</NewModal>
</template>
