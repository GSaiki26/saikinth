<script setup lang="ts">
import type { Labrinth } from '@modrinth/api-client'
import {
	BoxesIcon,
	BoxImportIcon,
	FileArchiveIcon,
	LeftArrowIcon,
	PackageSearchIcon,
	SearchIcon,
	SpinnerIcon,
	XIcon,
} from '@modrinth/assets'
import {
	Admonition,
	Avatar,
	BigOptionButton,
	Button,
	Combobox,
	type ComboboxOption,
	commonMessages,
	defineMessages,
	injectModrinthClient,
	injectNotificationManager,
	Input,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { refDebounced } from '@vueuse/core'
import { computed, ref, watch } from 'vue'

import { getAppLibErrorCode } from '@/features/local-servers/local-server'
import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import {
	importModpackLayer,
	planModpackLayerImport,
} from '@/platform/app-lib/modpack-layers/commands'
import type { PackLayerPlan, PackLayerSource } from '@/platform/app-lib/modpack-layers/types'
import { pickModpackFile } from '@/platform/dialogs'

import {
	allConflictsChosen,
	buildConflictChoices,
	type ConflictSelections,
	modpackLayerErrorMessage,
} from './layer-plan'
import { MODPACK_LAYER_ERROR_CODES } from './modpack-layer'
import PlanReview from './plan-review.vue'
import {
	localModpacksQueryOptions,
	modpackLayersQueryOptions,
	modrinthModpackSearchQueryOptions,
	modrinthProjectVersionsQueryOptions,
} from './queries'

type Stage = 'source' | 'modrinth' | 'local' | 'plan'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const client = injectModrinthClient()

const emit = defineEmits<{
	'open-local-modpacks': []
}>()

const messages = defineMessages({
	header: {
		id: 'app.modpack-layers.import-modal.header',
		defaultMessage: 'Import modpack',
	},
	description: {
		id: 'app.modpack-layers.import-modal.description',
		defaultMessage:
			'Adds a modpack to this instance next to the content it already has. Mods both provide use the newest version that fits.',
	},
	fromFile: {
		id: 'app.modpack-layers.import-modal.source.file',
		defaultMessage: 'From a file',
	},
	fromFileDescription: {
		id: 'app.modpack-layers.import-modal.source.file.description',
		defaultMessage: 'A .mrpack file on this computer. It is imported once and not followed.',
	},
	fromModrinth: {
		id: 'app.modpack-layers.import-modal.source.modrinth',
		defaultMessage: 'From Modrinth',
	},
	fromModrinthDescription: {
		id: 'app.modpack-layers.import-modal.source.modrinth.description',
		defaultMessage: 'Search modpacks for this game version and loader.',
	},
	fromLocal: {
		id: 'app.modpack-layers.import-modal.source.local',
		defaultMessage: 'From your modpacks',
	},
	fromLocalDescription: {
		id: 'app.modpack-layers.import-modal.source.local.description',
		defaultMessage: 'Modpacks exported from your instances. Their new revisions can be followed.',
	},
	modpackFileFilter: {
		id: 'app.modpack-layers.import-modal.file-filter',
		defaultMessage: 'Modrinth modpack',
	},
	searchPlaceholder: {
		id: 'app.modpack-layers.import-modal.search.placeholder',
		defaultMessage: 'Search modpacks',
	},
	noResults: {
		id: 'app.modpack-layers.import-modal.search.no-results',
		defaultMessage: 'No modpacks found for {gameVersion} {loader}.',
	},
	byAuthor: {
		id: 'app.modpack-layers.import-modal.search.by-author',
		defaultMessage: 'by {author}',
	},
	versionLabel: {
		id: 'app.modpack-layers.import-modal.version.label',
		defaultMessage: 'Version',
	},
	versionPlaceholder: {
		id: 'app.modpack-layers.import-modal.version.placeholder',
		defaultMessage: 'Select a version',
	},
	noVersions: {
		id: 'app.modpack-layers.import-modal.version.none',
		defaultMessage: 'This modpack has no version for {gameVersion} {loader}.',
	},
	manageLocal: {
		id: 'app.modpack-layers.import-modal.local.manage',
		defaultMessage: 'Manage your modpacks',
	},
	localRevision: {
		id: 'app.modpack-layers.import-modal.local.revision',
		defaultMessage: '{gameVersion} {loader} · revision {revision}',
	},
	planning: {
		id: 'app.modpack-layers.import-modal.plan.loading',
		defaultMessage: 'Checking what changes…',
	},
	newLayer: {
		id: 'app.modpack-layers.import-modal.plan.new-layer',
		defaultMessage: 'Imported modpack',
	},
	incompatibleHeader: {
		id: 'app.modpack-layers.import-modal.plan.incompatible.header',
		defaultMessage: 'This modpack can’t be added',
	},
	planExpired: {
		id: 'app.modpack-layers.import-modal.plan.expired',
		defaultMessage:
			'The instance changed since this check, so it was checked again. Review it before importing.',
	},
	errorHeader: {
		id: 'app.modpack-layers.import-modal.error.header',
		defaultMessage: 'Couldn’t import the modpack',
	},
	continueButton: {
		id: 'app.modpack-layers.import-modal.continue',
		defaultMessage: 'Continue',
	},
	importButton: {
		id: 'app.modpack-layers.import-modal.import',
		defaultMessage: 'Import',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const instance = ref<GameInstance | null>(null)
const stage = ref<Stage>('source')
const previousStage = ref<Stage>('source')
const isOpen = ref(false)

const source = ref<PackLayerSource | null>(null)
const plan = ref<PackLayerPlan | null>(null)
const planning = ref(false)
const importing = ref(false)
const planExpired = ref(false)
const errorCode = ref<string | null>(null)
/** Picked option index per conflict index. */
const choices = ref<ConflictSelections>({})
let planRequest = 0

watch(choices, () => {
	errorCode.value = null
})

const searchQuery = ref('')
const debouncedSearch = refDebounced(searchQuery, 300)
const selectedProject = ref<Labrinth.Projects.v2.SearchResultHit | null>(null)
const selectedVersionId = ref<string | undefined>(undefined)

const gameVersion = computed(() => instance.value?.game_version ?? '')
const loader = computed(() => instance.value?.loader ?? '')

const localModpacksQuery = useQuery(
	computed(() => ({ ...localModpacksQueryOptions(), enabled: isOpen.value })),
)
const localModpacks = computed(() =>
	localModpacksQuery.isError.value ? [] : (localModpacksQuery.data.value ?? []),
)

const searchResultsQuery = useQuery(
	computed(() => ({
		...modrinthModpackSearchQueryOptions(
			client,
			debouncedSearch.value.trim(),
			gameVersion.value,
			loader.value,
		),
		enabled: isOpen.value && stage.value === 'modrinth' && !!instance.value,
	})),
)
const searchResults = computed(() => searchResultsQuery.data.value?.hits ?? [])

const versionsQuery = useQuery(
	computed(() => ({
		...modrinthProjectVersionsQueryOptions(selectedProject.value?.project_id ?? ''),
		enabled: !!selectedProject.value,
	})),
)
const compatibleVersions = computed(() =>
	(versionsQuery.data.value ?? [])
		.filter(
			(version) =>
				version.game_versions.includes(gameVersion.value) &&
				(loader.value === 'vanilla' || version.loaders.includes(loader.value)),
		)
		.sort((a, b) => Date.parse(b.date_published) - Date.parse(a.date_published)),
)
const versionOptions = computed<ComboboxOption<string>[]>(() =>
	compatibleVersions.value.map((version) => ({
		value: version.id,
		label: version.version_number,
		subLabel: version.name !== version.version_number ? version.name : undefined,
	})),
)

const layersQuery = useQuery(
	computed(() => ({
		...modpackLayersQueryOptions(instance.value?.id ?? ''),
		enabled: isOpen.value && stage.value === 'plan' && !!instance.value,
	})),
)

const errorText = computed(() => {
	const descriptor = modpackLayerErrorMessage(errorCode.value)
	return descriptor ? formatMessage(descriptor) : null
})

const canImport = computed(
	() =>
		!!plan.value &&
		!plan.value.incompatible &&
		allConflictsChosen(plan.value, choices.value) &&
		!planning.value &&
		!importing.value,
)

function reset() {
	isOpen.value = false
	instance.value = null
	stage.value = 'source'
	previousStage.value = 'source'
	source.value = null
	plan.value = null
	planning.value = false
	importing.value = false
	planExpired.value = false
	errorCode.value = null
	choices.value = {}
	searchQuery.value = ''
	selectedProject.value = null
	selectedVersionId.value = undefined
	planRequest++
}

/** Opens the import flow for an instance. */
function show(target: GameInstance) {
	reset()
	instance.value = target
	isOpen.value = true
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

function goBack() {
	stage.value = stage.value === 'plan' ? previousStage.value : 'source'
	plan.value = null
	planExpired.value = false
	errorCode.value = null
	planRequest++
}

function handleCommandError(error: unknown): boolean {
	const code = getAppLibErrorCode(error)
	if (modpackLayerErrorMessage(code)) {
		errorCode.value = code
		return true
	}
	handleError(toError(error))
	return false
}

async function requestPlan(nextSource: PackLayerSource) {
	const target = instance.value
	if (!target) return

	if (stage.value !== 'plan') previousStage.value = stage.value
	stage.value = 'plan'
	source.value = nextSource
	plan.value = null
	choices.value = {}
	errorCode.value = null
	planning.value = true
	const request = ++planRequest

	try {
		const result = await planModpackLayerImport(target.id, nextSource)
		if (request === planRequest) plan.value = result
	} catch (error) {
		if (request === planRequest) handleCommandError(error)
	} finally {
		if (request === planRequest) planning.value = false
	}
}

async function pickFile() {
	const path = await pickModpackFile(formatMessage(messages.modpackFileFilter)).catch(
		(error: unknown) => {
			handleError(toError(error))
			return null
		},
	)
	if (path) await requestPlan({ type: 'file', path })
}

function selectProject(project: Labrinth.Projects.v2.SearchResultHit) {
	selectedProject.value = project
	selectedVersionId.value = undefined
}

async function planSelectedVersion() {
	const project = selectedProject.value
	const versionId = selectedVersionId.value ?? compatibleVersions.value[0]?.id
	if (!project || !versionId) return
	await requestPlan({ type: 'modrinth', projectId: project.project_id, versionId })
}

async function confirmImport() {
	const target = instance.value
	const current = plan.value
	if (!target || !current || !canImport.value) return

	importing.value = true
	try {
		await importModpackLayer(
			target.id,
			current.planId,
			buildConflictChoices(current, choices.value),
		)
		hide()
	} catch (error) {
		if (getAppLibErrorCode(error) === MODPACK_LAYER_ERROR_CODES.planExpired && source.value) {
			await requestPlan(source.value)
			planExpired.value = true
		} else {
			handleCommandError(error)
		}
	} finally {
		importing.value = false
	}
}

defineExpose({ show, hide })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="40rem"
		max-width="40rem"
		:on-hide="reset"
	>
		<div class="flex flex-col gap-4">
			<template v-if="stage === 'source'">
				<p class="m-0 leading-normal text-secondary">{{ formatMessage(messages.description) }}</p>
				<div class="flex flex-col gap-2">
					<BigOptionButton
						:icon="FileArchiveIcon"
						:title="formatMessage(messages.fromFile)"
						:description="formatMessage(messages.fromFileDescription)"
						@click="pickFile"
					/>
					<BigOptionButton
						:icon="PackageSearchIcon"
						:title="formatMessage(messages.fromModrinth)"
						:description="formatMessage(messages.fromModrinthDescription)"
						@click="stage = 'modrinth'"
					/>
					<BigOptionButton
						v-if="localModpacks.length > 0"
						:icon="BoxesIcon"
						:title="formatMessage(messages.fromLocal)"
						:description="formatMessage(messages.fromLocalDescription)"
						@click="stage = 'local'"
					/>
				</div>
			</template>

			<template v-else-if="stage === 'modrinth'">
				<Input
					v-model="searchQuery"
					:icon="SearchIcon"
					type="text"
					autocomplete="off"
					:spellcheck="false"
					clearable
					:placeholder="formatMessage(messages.searchPlaceholder)"
				/>
				<div class="flex max-h-80 flex-col gap-1 overflow-y-auto">
					<div v-if="searchResultsQuery.isLoading.value" class="flex justify-center p-4">
						<SpinnerIcon class="size-6 animate-spin text-secondary" />
					</div>
					<p v-else-if="searchResults.length === 0" class="m-0 p-2 text-center text-secondary">
						{{ formatMessage(messages.noResults, { gameVersion, loader }) }}
					</p>
					<button
						v-for="project in searchResults"
						:key="project.project_id"
						type="button"
						class="flex w-full items-center gap-3 rounded-2xl border-none p-2 text-left transition-colors hover:bg-surface-4"
						:class="
							selectedProject?.project_id === project.project_id
								? 'bg-brand-highlight'
								: 'bg-transparent'
						"
						@click="selectProject(project)"
					>
						<Avatar
							:src="project.icon_url"
							:alt="project.title"
							:tint-by="project.project_id"
							size="2.5rem"
							no-shadow
						/>
						<div class="flex min-w-0 flex-col">
							<span class="truncate font-semibold text-contrast">{{ project.title }}</span>
							<span class="truncate text-sm text-secondary">
								{{ formatMessage(messages.byAuthor, { author: project.author }) }}
							</span>
						</div>
					</button>
				</div>
				<div v-if="selectedProject" class="flex flex-col gap-2">
					<span class="font-semibold text-contrast">{{
						formatMessage(messages.versionLabel)
					}}</span>
					<div v-if="versionsQuery.isLoading.value" class="flex items-center">
						<SpinnerIcon class="size-5 animate-spin text-secondary" />
					</div>
					<p v-else-if="versionOptions.length === 0" class="m-0 text-secondary">
						{{ formatMessage(messages.noVersions, { gameVersion, loader }) }}
					</p>
					<Combobox
						v-else
						:model-value="selectedVersionId ?? versionOptions[0]?.value"
						:options="versionOptions"
						:placeholder="formatMessage(messages.versionPlaceholder)"
						@update:model-value="(value) => (selectedVersionId = value)"
					/>
				</div>
			</template>

			<template v-else-if="stage === 'local'">
				<div class="flex flex-col gap-2">
					<BigOptionButton
						v-for="pack in localModpacks"
						:key="pack.id"
						:icon="BoxesIcon"
						:title="pack.name"
						:description="
							formatMessage(messages.localRevision, {
								gameVersion: pack.gameVersion,
								loader: pack.loader,
								revision: pack.latestRevision,
							})
						"
						@click="requestPlan({ type: 'local', localModpackId: pack.id })"
					/>
				</div>
				<Button type="quiet" class="self-start" @click="emit('open-local-modpacks')">
					<BoxesIcon />
					{{ formatMessage(messages.manageLocal) }}
				</Button>
			</template>

			<template v-else>
				<Admonition v-if="planExpired" type="info" :body="formatMessage(messages.planExpired)" />
				<div v-if="planning" class="flex items-center gap-2 text-secondary">
					<SpinnerIcon class="size-5 animate-spin" />
					<span>{{ formatMessage(messages.planning) }}</span>
				</div>
				<PlanReview
					v-else-if="plan"
					v-model:selections="choices"
					:plan="plan"
					:layers="layersQuery.data.value ?? []"
					:pending-layer-name="formatMessage(messages.newLayer)"
					:incompatible-header="formatMessage(messages.incompatibleHeader)"
				/>
			</template>

			<Admonition
				v-if="errorText"
				type="critical"
				:header="formatMessage(messages.errorHeader)"
				:body="errorText"
			/>
		</div>

		<template #actions>
			<div class="flex justify-between gap-2">
				<Button v-if="stage !== 'source'" type="outlined" :disabled="importing" @click="goBack">
					<LeftArrowIcon />
					{{ formatMessage(commonMessages.backButton) }}
				</Button>
				<span v-else />
				<div class="flex gap-2">
					<Button type="outlined" :disabled="importing" @click="hide">
						<XIcon />
						{{ formatMessage(commonMessages.cancelButton) }}
					</Button>
					<Button
						v-if="stage === 'modrinth'"
						type="colored"
						color="brand"
						:disabled="!selectedProject || versionOptions.length === 0"
						@click="planSelectedVersion"
					>
						{{ formatMessage(messages.continueButton) }}
					</Button>
					<Button
						v-if="stage === 'plan'"
						type="colored"
						color="brand"
						:disabled="!canImport"
						@click="confirmImport"
					>
						<SpinnerIcon v-if="importing" class="animate-spin" />
						<BoxImportIcon v-else />
						{{ formatMessage(messages.importButton) }}
					</Button>
				</div>
			</div>
		</template>
	</NewModal>
</template>
