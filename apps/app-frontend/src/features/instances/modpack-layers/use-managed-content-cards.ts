import {
	commonMessages,
	injectNotificationManager,
	type ManagedContent,
	useVIntl,
} from '@modrinth/ui'
import { useQueries, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type Ref, watch } from 'vue'

import { useAppEvent } from '@/composables/use-app-event'
import { injectInstanceActions } from '@/features/instances/instance-actions/context'
import type { InstancePageContext } from '@/features/instances/instance-context'
import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import { setModpackLayerFollow } from '@/platform/app-lib/modpack-layers/commands'
import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

import { modpackLayerCard } from './layer-cards'
import {
	modpackLayerKeys,
	modpackLayersQueryOptions,
	modrinthProjectVersionsQueryOptions,
} from './queries'

interface ModpackLayerCardsOptions {
	instance: Readonly<Ref<GameInstance>>
	instancePage: InstancePageContext
	/** Whether the linked modpack is being switched to another version. */
	isModpackUpdating: Readonly<Ref<boolean>>
	/** Whether the instance is installing or updating. */
	isInstanceBusy: Readonly<Ref<boolean>>
	/** Opens the files a layer provides. */
	onView: (layer: PackLayer) => void
}

/**
 * Managed content cards of the additional modpack layers of an instance, shown after the card of
 * the instance link (linked modpack, server project or shared instance).
 */
export function useModpackLayerCards(options: ModpackLayerCardsOptions) {
	const { instance, instancePage, isModpackUpdating, isInstanceBusy } = options
	const { formatMessage } = useVIntl()
	const { handleError } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { removeModpackLayer, reviewModpackLayerUpdate } = injectInstanceActions()

	async function setLayerFollow(layer: PackLayer, follow: boolean) {
		const instanceId = instance.value.id
		try {
			await setModpackLayerFollow(instanceId, layer.id, follow)
		} catch (error) {
			handleError(toError(error))
		} finally {
			await queryClient.invalidateQueries({ queryKey: modpackLayerKeys.list(instanceId) })
		}
	}

	const layersQuery = useQuery(
		computed(() => ({
			...modpackLayersQueryOptions(instance.value.id),
			enabled: !!instance.value?.id && instance.value.install_stage === 'installed',
		})),
	)

	watch(layersQuery.error, (error) => {
		if (error) handleError(error)
	})

	useAppEvent('instance', async (event) => {
		if (event.instance_id !== instance.value?.id) return
		if (event.event !== 'edited' && event.event !== 'synced') return
		await queryClient.invalidateQueries({ queryKey: modpackLayerKeys.instance(event.instance_id) })
	})

	/**
	 * Layers that get a card of their own. When the instance is linked to a modpack, the lowest
	 * layer is that modpack and belongs to the instance link's card, even while that card is hidden.
	 */
	const additionalLayers = computed<PackLayer[]>(() => {
		const layers = [...(layersQuery.data.value ?? [])].sort((a, b) => a.position - b.position)
		const linkType = instance.value.link?.type
		const linkOwnsLowestLayer = linkType === 'modrinth_modpack' || linkType === 'imported_modpack'
		return linkOwnsLowestLayer ? layers.slice(1) : layers
	})

	/** Modrinth projects of layers with an update, whose latest version id needs a version number. */
	const updatableProjectIds = computed(() => [
		...new Set(
			additionalLayers.value.flatMap((layer) =>
				layer.sourceType === 'modrinth' && layer.latestAvailable && layer.projectId
					? [layer.projectId]
					: [],
			),
		),
	])

	const projectVersionsQueries = useQueries({
		queries: computed(() =>
			updatableProjectIds.value.map((projectId) => modrinthProjectVersionsQueryOptions(projectId)),
		),
	})

	/** Version numbers of the fetched Modrinth versions, by version id. */
	const versionNumbers = computed(
		() =>
			new Map(
				projectVersionsQueries.value.flatMap((query) =>
					(query.data ?? []).map((version) => [version.id, version.version_number] as const),
				),
			),
	)

	const layerCards = computed<ManagedContent[]>(() =>
		additionalLayers.value.map((layer) =>
			modpackLayerCard(layer, {
				instanceId: instancePage.instanceId.value,
				installing: isInstanceBusy.value,
				disabled: isModpackUpdating.value || isInstanceBusy.value,
				disabledText: formatMessage(commonMessages.updatingLabel),
				running: instancePage.playing.value,
				latestVersionNumber:
					layer.sourceType === 'modrinth' && layer.latestAvailable
						? (versionNumbers.value.get(layer.latestAvailable) ?? null)
						: null,
				formatMessage,
				onUpdate: (target) => reviewModpackLayerUpdate(instance.value, target),
				onSetFollow: (target, follow) => void setLayerFollow(target, follow),
				onRemove: (target, keepFiles) => removeModpackLayer(instance.value, target, keepFiles),
				onView: options.onView,
			}),
		),
	)

	/**
	 * Finds a layer by id, loading the layer list first if it has not loaded yet.
	 * A failed load resolves `null`; the layer list query reports the error.
	 */
	async function findLayer(layerId: string): Promise<PackLayer | null> {
		const loaded = additionalLayers.value.find((layer) => layer.id === layerId)
		if (loaded) return loaded
		const layers = await queryClient
			.ensureQueryData(modpackLayersQueryOptions(instance.value.id))
			.catch(() => [])
		return layers.find((layer) => layer.id === layerId) ?? null
	}

	return { additionalLayers, layerCards, findLayer }
}
