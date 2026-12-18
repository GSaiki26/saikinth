import {
	commonMessages,
	type ContentItem,
	injectNotificationManager,
	type ManagedContentData,
	type ManagedContentProject,
	type ManagedContentVersion,
	summarizeManagedContentCounts,
	useVIntl,
} from '@modrinth/ui'
import { useQueries, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, type Ref, ref, toValue, watch } from 'vue'

import { useAppEvent } from '@/composables/use-app-event'
import { injectInstanceActions } from '@/features/instances/instance-actions/context'
import { linkedModpackContentCountsQueryOptions } from '@/features/instances/queries'
import { toError } from '@/helpers/errors'
import { getInstanceIconUrl } from '@/helpers/instance'
import type { InstanceContentModpackData } from '@/helpers/instance-content'
import type { InstancePageContext } from '@/pages/instance/instance-context'
import type { SharedInstanceContext } from '@/pages/instance/shared-instance-context'
import { setModpackLayerFollow } from '@/platform/app-lib/modpack-layers/commands'
import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

import { modpackLayerCard } from './layer-cards'
import {
	modpackLayerKeys,
	modpackLayersQueryOptions,
	modrinthProjectVersionsQueryOptions,
} from './queries'

interface ManagedContentCardsOptions {
	instancePage: InstancePageContext
	sharedInstance: SharedInstanceContext
	/** Content provided by a server project or shared instance rather than a modpack. */
	sourcedItems: MaybeRefOrGetter<ContentItem[]>
	/** Whether the linked modpack is being switched to another version. */
	isModpackUpdating: Readonly<Ref<boolean>>
	/** Whether the instance is installing or updating. */
	isInstanceBusy: Readonly<Ref<boolean>>
}

/**
 * Managed content cards of the instance content page: the card of the instance link (linked
 * modpack, server project or shared instance) followed by one card per additional modpack layer.
 */
export function useManagedContentCards(options: ManagedContentCardsOptions) {
	const { instancePage, sharedInstance, isModpackUpdating, isInstanceBusy } = options
	const instance = instancePage.instance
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

	const linkedModpackProject = ref<ManagedContentProject | null>(null)
	const linkedModpackVersion = ref<ManagedContentVersion | null>(null)
	const localImportedModpackUnlinked = ref(false)

	watch(
		() => instance.value.link,
		() => {
			localImportedModpackUnlinked.value = false
		},
	)

	/** Whether the linked modpack's content can be listed. */
	const linkedContentEnabled = computed(
		() =>
			!!instance.value?.id &&
			!!instance.value?.link &&
			instance.value.install_stage === 'installed',
	)

	const linkedContentCountsQuery = useQuery(
		computed(() => ({
			...linkedModpackContentCountsQueryOptions(instance.value.id),
			enabled: linkedContentEnabled.value,
		})),
	)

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

	const localImportedModpackProject = computed<ManagedContentProject | null>(() => {
		const link = instance.value.link
		if (localImportedModpackUnlinked.value || link?.type !== 'imported_modpack') return null

		return {
			id: link.filename ?? instance.value.id,
			slug: link.filename ?? instance.value.id,
			title: link.name ?? instance.value.name,
			icon_url: getInstanceIconUrl(instance.value.icon_path) ?? undefined,
			filename: link.filename ?? undefined,
		}
	})

	/** The modpack shown on the instance link's card. */
	const displayedModpackProject = computed(
		() => linkedModpackProject.value ?? localImportedModpackProject.value,
	)

	const summary = computed(() =>
		linkedContentCountsQuery.isLoading.value
			? undefined
			: summarizeManagedContentCounts(
					instance.value.link ? (linkedContentCountsQuery.data.value ?? {}) : {},
					toValue(options.sourcedItems),
				),
	)

	/** Card of the instance link. */
	const managedContent = computed<ManagedContentData | null>(() => {
		const attachment = instance.value.shared_instance
		const sharedManager = sharedInstance.manager.value
		const linkedProject = instancePage.linkedProject.value
		const linkType = instance.value.link?.type
		const isSharedOwner = attachment?.role === 'owner'

		if (
			(linkType === 'server_project' || linkType === 'server_project_modpack') &&
			!summary.value?.length
		) {
			return null
		}

		if (
			!isSharedOwner &&
			(attachment || linkType === 'server_project' || linkType === 'server_project_modpack')
		) {
			const serverManaged =
				sharedManager?.type === 'server' ||
				!!attachment?.server_manager_name ||
				linkType === 'server_project' ||
				linkType === 'server_project_modpack' ||
				(!attachment && instancePage.isServerInstance.value)
			const managerName = serverManaged
				? (sharedManager?.name ??
					attachment?.server_manager_name ??
					linkedProject?.name ??
					instance.value.name)
				: (sharedManager?.name ?? instance.value.name)
			const managerIcon = serverManaged
				? (sharedManager?.avatarUrl ??
					getInstanceIconUrl(attachment?.server_manager_icon_url) ??
					linkedProject?.icon_url ??
					undefined)
				: (sharedManager?.avatarUrl ?? getInstanceIconUrl(instance.value.icon_path) ?? undefined)
			const managerLink = serverManaged
				? linkedProject
					? {
							path: `/project/${linkedProject.slug ?? linkedProject.id}`,
							query: { i: instancePage.instanceId.value },
						}
					: undefined
				: sharedManager?.type === 'user'
					? `/user/${encodeURIComponent(sharedManager.name)}`
					: undefined

			return {
				card: {
					kind: serverManaged ? 'server' : 'shared-instance',
					installing: isInstanceBusy.value,
					manager: {
						name: managerName,
						iconUrl: managerIcon,
						link: managerLink,
					},
					summary: summary.value,
					syncedAt: sharedInstance.lastUpdateCheckAt.value,
					updateAvailable: instancePage.sharedInstanceUpdateAvailable.value,
				},
				disabled: attachment?.status === 'applying' || isInstanceBusy.value,
				disabledText: formatMessage(commonMessages.updatingLabel),
			}
		}

		const project = displayedModpackProject.value
		if (!project) return null

		return {
			card: {
				kind: 'modpack',
				installing: isInstanceBusy.value,
				manager: {
					name: project.title,
					iconUrl: project.icon_url ?? undefined,
					link: linkedModpackProject.value
						? {
								path: `/project/${project.slug ?? project.id}`,
								query: { i: instancePage.instanceId.value },
							}
						: undefined,
				},
				summary: summary.value,
				versionNumber: linkedModpackVersion.value?.version_number,
				versionLink:
					linkedModpackProject.value && linkedModpackVersion.value
						? {
								path: `/project/${linkedModpackProject.value.slug ?? linkedModpackProject.value.id}/version/${linkedModpackVersion.value.id}`,
								query: { i: instancePage.instanceId.value },
							}
						: undefined,
				updatedAt: linkedModpackVersion.value?.date_published,
			},
			disabled: isModpackUpdating.value || isInstanceBusy.value,
			disabledText: formatMessage(commonMessages.updatingLabel),
		}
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

	const managedContents = computed<ManagedContentData[]>(() => {
		const linkCard = managedContent.value
		const layerCards = additionalLayers.value.map((layer) =>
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
			}),
		)
		return linkCard ? [linkCard, ...layerCards] : layerCards
	})

	/** The additional layer a card belongs to, or `undefined` for the instance link's card. */
	function layerOfCard(managed: ManagedContentData | undefined): PackLayer | undefined {
		if (!managed?.id) return undefined
		return additionalLayers.value.find((layer) => layer.id === managed.id)
	}

	/** Applies the linked modpack resolved by the instance content load. */
	function setLinkedModpack(modpack: InstanceContentModpackData | null) {
		linkedModpackProject.value = modpack?.project ?? null
		linkedModpackVersion.value = modpack?.version ?? null
	}

	/** Hides the linked modpack's card right after the instance is unlinked. */
	function clearLinkedModpack() {
		setLinkedModpack(null)
		localImportedModpackUnlinked.value = true
	}

	return {
		linkedModpackProject,
		linkedModpackVersion,
		displayedModpackProject,
		linkedContentEnabled,
		managedContent,
		managedContents,
		layerOfCard,
		setLinkedModpack,
		clearLinkedModpack,
	}
}
