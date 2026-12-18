<script setup lang="ts">
import { DownloadIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	Admonition,
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import { getAppLibErrorCode } from '@/features/local-servers/local-server'
import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import {
	planModpackLayerUpdate,
	updateModpackLayer,
} from '@/platform/app-lib/modpack-layers/commands'
import type { PackLayer, PackLayerPlan } from '@/platform/app-lib/modpack-layers/types'

import { formatLayerVersion } from './layer-cards'
import {
	allConflictsChosen,
	buildConflictChoices,
	type ConflictSelections,
	modpackLayerErrorMessage,
} from './layer-plan'
import { MODPACK_LAYER_ERROR_CODES } from './modpack-layer'
import PlanReview from './plan-review.vue'
import { modpackLayersQueryOptions, modrinthProjectVersionsQueryOptions } from './queries'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	header: {
		id: 'app.modpack-layers.update-modal.header',
		defaultMessage: 'Update {name}',
	},
	targetVersion: {
		id: 'app.modpack-layers.update-modal.target-version',
		defaultMessage: 'Updates {current} to {latest}.',
	},
	planning: {
		id: 'app.modpack-layers.update-modal.loading',
		defaultMessage: 'Checking what changes…',
	},
	incompatibleHeader: {
		id: 'app.modpack-layers.update-modal.incompatible.header',
		defaultMessage: 'This update can’t be applied',
	},
	planExpired: {
		id: 'app.modpack-layers.update-modal.expired',
		defaultMessage:
			'The instance changed since this check, so it was checked again. Review it before updating.',
	},
	errorHeader: {
		id: 'app.modpack-layers.update-modal.error.header',
		defaultMessage: 'Couldn’t update the modpack',
	},
	updateButton: {
		id: 'app.modpack-layers.update-modal.update',
		defaultMessage: 'Update',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const instance = ref<GameInstance | null>(null)
const layer = ref<PackLayer | null>(null)
const isOpen = ref(false)
const plan = ref<PackLayerPlan | null>(null)
const planning = ref(false)
const updating = ref(false)
const planExpired = ref(false)
const errorCode = ref<string | null>(null)
const selections = ref<ConflictSelections>({})
let planRequest = 0

watch(selections, () => {
	errorCode.value = null
})

const layersQuery = useQuery(
	computed(() => ({
		...modpackLayersQueryOptions(instance.value?.id ?? ''),
		enabled: isOpen.value && !!instance.value,
	})),
)

const projectVersionsQuery = useQuery(
	computed(() => ({
		...modrinthProjectVersionsQueryOptions(layer.value?.projectId ?? ''),
		enabled:
			isOpen.value &&
			layer.value?.sourceType === 'modrinth' &&
			!!layer.value.latestAvailable &&
			!!layer.value.projectId,
	})),
)

/** Current and latest version of the layer, for the summary line. */
const versionChange = computed(() => {
	const target = layer.value
	if (!target?.latestAvailable) return null
	const current = target.sourceType === 'local' ? target.revision : target.versionNumber
	if (current === null) return null
	return {
		current: formatLayerVersion(target, current, formatMessage),
		latest: formatLayerVersion(
			target,
			latestVersionLabel(target, target.latestAvailable),
			formatMessage,
		),
	}
})

/** The version number of a Modrinth layer's latest version id, or the raw value until it resolves. */
function latestVersionLabel(target: PackLayer, latest: string): string {
	if (target.sourceType !== 'modrinth') return latest
	return (
		projectVersionsQuery.data.value?.find((version) => version.id === latest)?.version_number ??
		latest
	)
}

const errorText = computed(() => {
	const descriptor = modpackLayerErrorMessage(errorCode.value)
	return descriptor ? formatMessage(descriptor) : null
})

const canUpdate = computed(
	() =>
		!!plan.value &&
		!plan.value.incompatible &&
		allConflictsChosen(plan.value, selections.value) &&
		!planning.value &&
		!updating.value,
)

function reset() {
	isOpen.value = false
	instance.value = null
	layer.value = null
	plan.value = null
	planning.value = false
	updating.value = false
	planExpired.value = false
	errorCode.value = null
	selections.value = {}
	planRequest++
}

function handleCommandError(error: unknown) {
	const code = getAppLibErrorCode(error)
	if (modpackLayerErrorMessage(code)) {
		errorCode.value = code
		return
	}
	handleError(toError(error))
}

async function requestPlan() {
	const target = instance.value
	const targetLayer = layer.value
	if (!target || !targetLayer) return

	plan.value = null
	selections.value = {}
	errorCode.value = null
	planning.value = true
	const request = ++planRequest

	try {
		const result = await planModpackLayerUpdate(target.id, targetLayer.id)
		if (request === planRequest) plan.value = result
	} catch (error) {
		if (request === planRequest) handleCommandError(error)
	} finally {
		if (request === planRequest) planning.value = false
	}
}

/** Plans and applies the update of a followed modpack layer to its latest available version. */
function show(target: GameInstance, targetLayer: PackLayer) {
	reset()
	instance.value = target
	layer.value = targetLayer
	isOpen.value = true
	modal.value?.show()
	void requestPlan()
}

function hide() {
	modal.value?.hide()
}

async function confirmUpdate() {
	const target = instance.value
	const targetLayer = layer.value
	const current = plan.value
	if (!target || !targetLayer || !current || !canUpdate.value) return

	updating.value = true
	try {
		await updateModpackLayer(
			target.id,
			targetLayer.id,
			current.planId,
			buildConflictChoices(current, selections.value),
		)
		hide()
	} catch (error) {
		if (getAppLibErrorCode(error) === MODPACK_LAYER_ERROR_CODES.planExpired) {
			await requestPlan()
			planExpired.value = true
		} else {
			handleCommandError(error)
		}
	} finally {
		updating.value = false
	}
}

defineExpose({ show, hide })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header, { name: layer?.name ?? '' })"
		width="40rem"
		max-width="40rem"
		:on-hide="reset"
	>
		<div class="flex flex-col gap-4">
			<p v-if="versionChange" class="m-0 leading-normal text-secondary">
				{{ formatMessage(messages.targetVersion, versionChange) }}
			</p>
			<Admonition v-if="planExpired" type="info" :body="formatMessage(messages.planExpired)" />
			<div v-if="planning" class="flex items-center gap-2 text-secondary">
				<SpinnerIcon class="size-5 animate-spin" />
				<span>{{ formatMessage(messages.planning) }}</span>
			</div>
			<PlanReview
				v-else-if="plan && layer"
				v-model:selections="selections"
				:plan="plan"
				:layers="layersQuery.data.value ?? []"
				:pending-layer-name="layer.name"
				:incompatible-header="formatMessage(messages.incompatibleHeader)"
			/>
			<Admonition
				v-if="errorText"
				type="critical"
				:header="formatMessage(messages.errorHeader)"
				:body="errorText"
			/>
		</div>

		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" :disabled="updating" @click="hide">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :disabled="!canUpdate" @click="confirmUpdate">
					<SpinnerIcon v-if="updating" class="animate-spin" />
					<DownloadIcon v-else />
					{{ formatMessage(messages.updateButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
