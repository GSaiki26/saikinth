<script setup lang="ts">
import type { IconConfig } from '@modrinth/api-client'
import {
	type CreationFlowContextValue,
	CreationFlowModal,
	injectNotificationManager,
} from '@modrinth/ui'
import { ref } from 'vue'
import type { ComponentExposed } from 'vue-component-type-helpers'
import { useRouter } from 'vue-router'

import IconEditorModal from '@/components/ui/instance_settings/InstanceIconEditorModal.vue'
import { useAppEvent } from '@/composables/use-app-event'
import { toError } from '@/helpers/errors'
import { installJobInstanceId } from '@/helpers/install'
import { getInstanceIconUrl, list } from '@/helpers/instance'
import { get_loader_versions as getLoaderManifest } from '@/helpers/metadata.js'
import type { GameInstance } from '@/helpers/types'
import { createLocalServer } from '@/platform/app-lib/local-servers/commands'

import DisabledClientOnlyModal from './disabled-client-only-modal.vue'
import DuplicateAsServerModal from './duplicate-as-server-modal.vue'
import EulaModal from './eula-modal.vue'
import { isLocalServerLoader, LOCAL_SERVER_LOADERS } from './local-server'

const { handleError } = injectNotificationManager()
const router = useRouter()

const creationModal = ref<ComponentExposed<typeof CreationFlowModal>>()
const iconEditorModal = ref<InstanceType<typeof IconEditorModal>>()
const eulaModal = ref<InstanceType<typeof EulaModal>>()
const duplicateModal = ref<InstanceType<typeof DuplicateAsServerModal>>()
const disabledClientOnlyModal = ref<InstanceType<typeof DisabledClientOnlyModal>>()
const generatedIcon = ref<{ path: string; config: IconConfig } | null>(null)

const creationLoaders = LOCAL_SERVER_LOADERS.filter((loader) => loader !== 'vanilla')
const sessionStartedAt = Date.now()
const promptedJobIds = new Set<string>()

async function fetchExistingInstanceNames() {
	const instances = await list().catch((error) => handleError(toError(error)))
	return instances?.map((instance) => instance.name) ?? []
}

async function randomizeIcon() {
	const generated = await iconEditorModal.value?.randomizeAndSave()
	if (!generated) return null
	generatedIcon.value = { path: generated.iconPath, config: generated.config }
	return { path: generated.iconPath, previewUrl: getInstanceIconUrl(generated.iconPath) ?? '' }
}

function customizeIcon() {
	iconEditorModal.value?.show()
}

function onIconSaved(iconPath: string, config: IconConfig) {
	generatedIcon.value = { path: iconPath, config }
	const context = creationModal.value?.ctx
	if (!context) return
	context.instanceIcon.value = null
	context.instanceIconUrl.value = getInstanceIconUrl(iconPath)
	context.instanceIconPath.value = iconPath
}

async function handleCreate(config: CreationFlowContextValue) {
	const loader = config.selectedLoader.value ?? 'vanilla'
	if (!isLocalServerLoader(loader) || !config.selectedGameVersion.value) return

	const iconPath = config.instanceIconPath.value ?? null
	try {
		const job = await createLocalServer({
			name: config.instanceName.value.trim() || config.autoInstanceName.value,
			gameVersion: config.selectedGameVersion.value,
			loader,
			loaderVersion: config.hideLoaderVersion.value
				? null
				: (config.selectedLoaderVersion.value ?? config.loaderVersionType.value),
			iconPath,
			iconConfig:
				iconPath && generatedIcon.value?.path === iconPath ? generatedIcon.value.config : null,
		})
		creationModal.value?.hide()
		const instanceId = installJobInstanceId(job)
		if (instanceId) await router.push(`/instance/${encodeURIComponent(instanceId)}`)
	} catch (error) {
		config.loading.value = false
		handleError(toError(error))
	}
}

/** Opens the creation flow directly at the custom setup stage; local servers have no modpack path. */
function showCreate() {
	generatedIcon.value = null
	void creationModal.value?.show((context) => context.setSetupType('custom'))
}

/**
 * Prompts once per succeeded install job that disabled client-only mods. Jobs that finished before
 * this app session started are skipped, so old jobs replayed on startup never prompt again.
 */
useAppEvent('install_job', (job) => {
	if (job.status !== 'succeeded' || job.disabled_client_only.length === 0) return
	if (promptedJobIds.has(job.job_id)) return
	if (job.finished && Date.parse(job.finished) < sessionStartedAt) return

	const instanceId = installJobInstanceId(job)
	if (!instanceId) return
	promptedJobIds.add(job.job_id)
	disabledClientOnlyModal.value?.enqueue(instanceId, job.disabled_client_only)
})

defineExpose({
	showCreate,
	confirmEula: () => eulaModal.value?.confirm() ?? Promise.resolve(false),
	duplicateAsServer: (instance: GameInstance) => duplicateModal.value?.show(instance),
})
</script>

<template>
	<CreationFlowModal
		ref="creationModal"
		type="local-server"
		show-snapshot-toggle
		:available-loaders="creationLoaders"
		:fetch-existing-instance-names="fetchExistingInstanceNames"
		:get-loader-manifest="getLoaderManifest"
		:randomize-instance-icon="randomizeIcon"
		:customize-instance-icon="customizeIcon"
		@create="handleCreate"
	/>
	<IconEditorModal ref="iconEditorModal" :config="generatedIcon?.config" @saved="onIconSaved" />
	<EulaModal ref="eulaModal" />
	<DuplicateAsServerModal ref="duplicateModal" />
	<DisabledClientOnlyModal ref="disabledClientOnlyModal" />
</template>
