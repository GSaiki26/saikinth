<script setup lang="ts">
import { injectNotificationManager } from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { useOnline } from '@vueuse/core'
import { computed, nextTick, ref } from 'vue'

import ExportModal from '@/components/ui/ExportModal.vue'
import IconEditorModal from '@/components/ui/instance_settings/InstanceIconEditorModal.vue'
import ConfirmDeleteInstanceModal from '@/components/ui/modal/ConfirmDeleteInstanceModal.vue'
import RemoveInstalledProjectModal from '@/features/instances/content-removal/remove-installed-project-modal.vue'
import type { RemoveInstalledProjectRequest } from '@/features/instances/content-removal/use-remove-installed-project'
import DuplicateInstanceModal from '@/features/instances/duplicate-instance-modal.vue'
import ModpackLayerImportModal from '@/features/instances/modpack-layers/import-modal.vue'
import LocalModpacksModal from '@/features/instances/modpack-layers/local-modpacks-modal.vue'
import RemoveModpackLayerModal from '@/features/instances/modpack-layers/remove-layer-modal.vue'
import UpdateModpackLayerModal from '@/features/instances/modpack-layers/update-layer-modal.vue'
import InstanceSettingsModal from '@/features/instances/settings-modal/index.vue'
import type { InstanceSettingsTabId } from '@/features/instances/settings-modal/instance-settings-context'
import { toError } from '@/helpers/errors'
import { remove } from '@/helpers/instance'
import type { GameInstance } from '@/helpers/types'
import { instanceDetailQueryOptions, instanceKeys } from '@/pages/instance/query-options'
import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

const { handleError } = injectNotificationManager()
const queryClient = useQueryClient()
const online = useOnline()
const offline = computed(() => !online.value)

const deleteModal = ref<InstanceType<typeof ConfirmDeleteInstanceModal>>()
const iconEditorModal = ref<InstanceType<typeof IconEditorModal>>()
const duplicateModal = ref<InstanceType<typeof DuplicateInstanceModal>>()
const settingsModal = ref<InstanceType<typeof InstanceSettingsModal>>()
const importModpackModal = ref<InstanceType<typeof ModpackLayerImportModal>>()
const removeLayerModal = ref<InstanceType<typeof RemoveModpackLayerModal>>()
const updateLayerModal = ref<InstanceType<typeof UpdateModpackLayerModal>>()
const exportModal = ref<InstanceType<typeof ExportModal>>()
const localModpacksModal = ref<InstanceType<typeof LocalModpacksModal>>()
const removeInstalledProjectModal = ref<InstanceType<typeof RemoveInstalledProjectModal>>()
const exportInstance = ref<GameInstance | null>(null)
const instanceToDelete = ref<GameInstance | null>(null)
const iconEditorInstance = ref<GameInstance | null>(null)
const settingsInstanceId = ref<string | null>(null)
const settingsInstanceSeed = ref<GameInstance | null>(null)
const instancesToDelete = computed(() => (instanceToDelete.value ? [instanceToDelete.value] : []))

const settingsDetailQuery = useQuery(
	computed(() => ({
		...instanceDetailQueryOptions(settingsInstanceId.value ?? ''),
		enabled: !!settingsInstanceId.value,
	})),
)

const settingsInstance = computed(
	() => settingsDetailQuery.data.value ?? settingsInstanceSeed.value,
)

function confirmDelete(instance: GameInstance) {
	instanceToDelete.value = instance
	deleteModal.value?.show()
}

async function deleteInstance() {
	if (!instanceToDelete.value) return

	await remove(instanceToDelete.value.id).catch((error) => handleError(toError(error)))
	instanceToDelete.value = null
}

async function editIcon(instance: GameInstance) {
	iconEditorInstance.value = instance
	await nextTick()
	iconEditorModal.value?.show()
}

function duplicateInstance(instance: GameInstance) {
	duplicateModal.value?.show(instance)
}

async function openSettings(instance: GameInstance, tab?: InstanceSettingsTabId) {
	settingsInstanceSeed.value = instance
	settingsInstanceId.value = instance.id
	queryClient.setQueryData(instanceKeys.detail(instance.id), instance)
	await nextTick()
	settingsModal.value?.show(tab)
}

async function handleSettingsUnlinked() {
	const instanceId = settingsInstanceId.value
	if (!instanceId) return
	await Promise.all([
		queryClient.invalidateQueries({ queryKey: instanceKeys.detail(instanceId) }),
		queryClient.invalidateQueries({ queryKey: instanceKeys.list() }),
	])
}

function importModpack(instance: GameInstance) {
	importModpackModal.value?.show(instance)
}

function removeModpackLayer(instance: GameInstance, layer: PackLayer, keepFiles: boolean) {
	removeLayerModal.value?.show(instance, layer, keepFiles)
}

function reviewModpackLayerUpdate(instance: GameInstance, layer: PackLayer) {
	updateLayerModal.value?.show(instance, layer)
}

async function exportModpack(instance: GameInstance) {
	exportInstance.value = instance
	await nextTick()
	exportModal.value?.show()
}

function openLocalModpacks() {
	localModpacksModal.value?.show()
}

async function removeInstalledProject(request: RemoveInstalledProjectRequest) {
	return (await removeInstalledProjectModal.value?.removeInstalledProject(request)) ?? false
}

defineExpose({
	confirmDelete,
	editIcon,
	duplicateInstance,
	openSettings,
	importModpack,
	removeModpackLayer,
	reviewModpackLayerUpdate,
	exportModpack,
	openLocalModpacks,
	removeInstalledProject,
})
</script>

<template>
	<ConfirmDeleteInstanceModal
		ref="deleteModal"
		:instances="instancesToDelete"
		@delete="deleteInstance"
	/>
	<IconEditorModal
		ref="iconEditorModal"
		:instance-id="iconEditorInstance?.id"
		:config="iconEditorInstance?.icon_config"
	/>
	<DuplicateInstanceModal ref="duplicateModal" />
	<ModpackLayerImportModal ref="importModpackModal" @open-local-modpacks="openLocalModpacks" />
	<ExportModal
		v-if="exportInstance"
		:key="exportInstance.id"
		ref="exportModal"
		:instance="exportInstance"
	/>
	<LocalModpacksModal ref="localModpacksModal" />
	<RemoveModpackLayerModal ref="removeLayerModal" />
	<UpdateModpackLayerModal ref="updateLayerModal" />
	<RemoveInstalledProjectModal ref="removeInstalledProjectModal" />
	<InstanceSettingsModal
		v-if="settingsInstance"
		:key="settingsInstance.id"
		ref="settingsModal"
		:instance="settingsInstance"
		:offline="offline"
		@unlinked="handleSettingsUnlinked"
	/>
</template>
