import { createContext } from '@modrinth/ui'
import { useTemplateRef } from 'vue'

import type { RemoveInstalledProjectRequest } from '@/features/instances/content-removal/use-remove-installed-project'
import type { InstanceSettingsTabId } from '@/features/instances/settings-modal/instance-settings-context'
import type { GameInstance } from '@/helpers/types'
import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

import type InstanceActionModals from './instance-action-modals.vue'

export interface InstanceActionsContext {
	confirmDelete: (instance: GameInstance) => void
	editIcon: (instance: GameInstance) => void
	duplicateInstance: (instance: GameInstance) => void
	openSettings: (instance: GameInstance, tab?: InstanceSettingsTabId) => void
	/** Starts the flow that adds a modpack as a new layer. */
	importModpack: (instance: GameInstance) => void
	/** Asks to detach (`keepFiles`) or remove a modpack layer. */
	removeModpackLayer: (instance: GameInstance, layer: PackLayer, keepFiles: boolean) => void
	/** Reviews and applies the update of a followed modpack layer. */
	reviewModpackLayerUpdate: (instance: GameInstance, layer: PackLayer) => void
	/** Opens the export modal: export a file or publish a followable modpack. */
	exportModpack: (instance: GameInstance) => void
	/** Opens the list of modpacks kept by the app. */
	openLocalModpacks: () => void
	/**
	 * Confirms and removes an installed project's files from an instance, as the Content tab does.
	 * Resolves `true` once removed; `false` when cancelled, not removable, or failed (already reported).
	 */
	removeInstalledProject: (request: RemoveInstalledProjectRequest) => Promise<boolean>
}

export const [injectInstanceActions, provideInstanceActions] =
	createContext<InstanceActionsContext>('InstanceActionModals', 'instanceActions')

export function setupInstanceActionsProvider(): InstanceActionsContext {
	const modals = useTemplateRef<InstanceType<typeof InstanceActionModals>>('instanceActionModals')

	return provideInstanceActions({
		confirmDelete: (instance) => modals.value?.confirmDelete(instance),
		editIcon: (instance) => void modals.value?.editIcon(instance),
		duplicateInstance: (instance) => modals.value?.duplicateInstance(instance),
		openSettings: (instance, tab) => void modals.value?.openSettings(instance, tab),
		importModpack: (instance) => modals.value?.importModpack(instance),
		removeModpackLayer: (instance, layer, keepFiles) =>
			modals.value?.removeModpackLayer(instance, layer, keepFiles),
		reviewModpackLayerUpdate: (instance, layer) =>
			modals.value?.reviewModpackLayerUpdate(instance, layer),
		exportModpack: (instance) => void modals.value?.exportModpack(instance),
		openLocalModpacks: () => modals.value?.openLocalModpacks(),
		removeInstalledProject: async (request) =>
			(await modals.value?.removeInstalledProject(request)) ?? false,
	})
}
