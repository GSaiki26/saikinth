import { BellIcon, BellRingIcon, DownloadIcon, TrashIcon, UnlinkIcon } from '@modrinth/assets'
import {
	type ButtonMenuOption,
	defineMessages,
	type ManagedContent,
	type ManagedContentAction,
	type ManagedContentStatus,
	summarizeManagedContentCounts,
	type VIntlFormatters,
} from '@modrinth/ui'

import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

const messages = defineMessages({
	detachLayer: {
		id: 'app.modpack-layers.card.detach',
		defaultMessage: 'Detach',
	},
	removeLayer: {
		id: 'app.modpack-layers.card.remove',
		defaultMessage: 'Remove',
	},
	followUpdates: {
		id: 'app.modpack-layers.card.follow',
		defaultMessage: 'Follow updates',
	},
	stopFollowing: {
		id: 'app.modpack-layers.card.stop-following',
		defaultMessage: 'Stop following updates',
	},
	update: {
		id: 'app.modpack-layers.card.update',
		defaultMessage: 'Update',
	},
	stopToUpdate: {
		id: 'app.modpack-layers.card.stop-to-update',
		defaultMessage: 'Stop the instance to update',
	},
	updateAvailable: {
		id: 'app.modpack-layers.card.status.update-available',
		defaultMessage: 'Update available',
	},
	updateAvailableTooltip: {
		id: 'app.modpack-layers.card.status.update-available.tooltip',
		defaultMessage: 'Version {version} is available.',
	},
	localRevision: {
		id: 'app.modpack-layers.card.local-revision',
		defaultMessage: 'Revision {revision}',
	},
	pending: {
		id: 'app.modpack-layers.card.status.pending',
		defaultMessage: 'Waiting to update',
	},
	pendingTooltip: {
		id: 'app.modpack-layers.card.status.pending.tooltip',
		defaultMessage: 'The update can be applied once the instance stops.',
	},
	applying: {
		id: 'app.modpack-layers.card.status.applying',
		defaultMessage: 'Updating…',
	},
	needsAttention: {
		id: 'app.modpack-layers.card.status.needs-attention',
		defaultMessage: 'Needs attention',
	},
	needsAttentionTooltip: {
		id: 'app.modpack-layers.card.status.needs-attention.tooltip',
		defaultMessage:
			'A version clash during the last update could not be resolved, so the current version was kept. Update to choose which version to use.',
	},
	error: {
		id: 'app.modpack-layers.card.status.error',
		defaultMessage: 'Update failed',
	},
	errorTooltip: {
		id: 'app.modpack-layers.card.status.error.tooltip',
		defaultMessage: 'The last update check or update of this modpack failed.',
	},
})

/** A layer version for display: "Revision {revision}" for local packs, the version number otherwise. */
export function formatLayerVersion(
	layer: Pick<PackLayer, 'sourceType'>,
	version: string | number,
	formatMessage: VIntlFormatters['formatMessage'],
): string {
	return layer.sourceType === 'local'
		? formatMessage(messages.localRevision, { revision: version })
		: String(version)
}

interface ModpackLayerCardOptions {
	instanceId: string
	installing: boolean
	disabled: boolean
	disabledText: string
	/** Whether the instance or server is running; files can't change until it stops. */
	running: boolean
	/** Version number of `layer.latestAvailable` when it is a Modrinth version id, once resolved. */
	latestVersionNumber: string | null
	formatMessage: VIntlFormatters['formatMessage']
	onUpdate: (layer: PackLayer) => void
	onSetFollow: (layer: PackLayer, follow: boolean) => void
	onRemove: (layer: PackLayer, keepFiles: boolean) => void
	onView: (layer: PackLayer) => void
}

function layerStatus(
	layer: PackLayer,
	options: ModpackLayerCardOptions,
): ManagedContentStatus | undefined {
	const { formatMessage } = options
	switch (layer.syncStatus) {
		case 'update_available':
			return {
				label: formatMessage(messages.updateAvailable),
				tone: 'brand',
				tooltip: layer.latestAvailable
					? formatMessage(messages.updateAvailableTooltip, {
							version: formatLayerVersion(
								layer,
								options.latestVersionNumber ?? layer.latestAvailable,
								formatMessage,
							),
						})
					: undefined,
			}
		case 'pending':
			return {
				label: formatMessage(messages.pending),
				tone: 'blue',
				tooltip: formatMessage(messages.pendingTooltip),
			}
		case 'applying':
			return { label: formatMessage(messages.applying), tone: 'blue', busy: true }
		case 'needs_attention':
			return {
				label: formatMessage(messages.needsAttention),
				tone: 'orange',
				tooltip: formatMessage(messages.needsAttentionTooltip),
			}
		case 'error':
			return {
				label: formatMessage(messages.error),
				tone: 'red',
				tooltip: formatMessage(messages.errorTooltip),
			}
		case 'up_to_date':
			return undefined
	}
}

/** Whether the layer has an update the user can review and apply. */
function canReviewUpdate(layer: PackLayer): boolean {
	switch (layer.syncStatus) {
		case 'update_available':
		case 'pending':
		case 'needs_attention':
			return true
		case 'error':
			return !!layer.latestAvailable
		case 'applying':
		case 'up_to_date':
			return false
	}
}

function layerAction(
	layer: PackLayer,
	options: ModpackLayerCardOptions,
): ManagedContentAction | undefined {
	if (!canReviewUpdate(layer)) return undefined
	return {
		label: options.formatMessage(messages.update),
		icon: DownloadIcon,
		disabled: options.running,
		tooltip: options.running ? options.formatMessage(messages.stopToUpdate) : undefined,
		run: () => options.onUpdate(layer),
	}
}

function layerOverflowOptions(
	layer: PackLayer,
	options: ModpackLayerCardOptions,
): ButtonMenuOption[] {
	const { formatMessage } = options
	return [
		{
			id: 'follow-layer',
			label: formatMessage(layer.followUpdates ? messages.stopFollowing : messages.followUpdates),
			icon: layer.followUpdates ? BellIcon : BellRingIcon,
			shown: layer.sourceType !== 'file',
			action: () => options.onSetFollow(layer, !layer.followUpdates),
		},
		{ type: 'divider', shown: layer.sourceType !== 'file' },
		{
			id: 'detach-layer',
			label: formatMessage(messages.detachLayer),
			icon: UnlinkIcon,
			action: () => options.onRemove(layer, true),
		},
		{
			id: 'remove-layer',
			label: formatMessage(messages.removeLayer),
			icon: TrashIcon,
			tone: 'red',
			action: () => options.onRemove(layer, false),
		},
	]
}

/**
 * Card for a modpack layer stacked on top of the instance's linked modpack, with its update state.
 * Version switching and installation settings stay on the linked modpack's card.
 */
export function modpackLayerCard(
	layer: PackLayer,
	options: ModpackLayerCardOptions,
): ManagedContent {
	const query = { i: options.instanceId }
	const disabled = options.disabled || layer.syncStatus === 'applying'
	return {
		id: layer.id,
		locked: true,
		view: () => options.onView(layer),
		card: {
			kind: 'modpack',
			installing: options.installing,
			manager: {
				name: layer.name,
				iconUrl: layer.iconUrl ?? undefined,
				link: layer.projectId ? { path: `/project/${layer.projectId}`, query } : undefined,
			},
			summary: summarizeManagedContentCounts(layer.counts, []),
			versionNumber: layer.versionNumber ?? undefined,
			versionLink:
				layer.projectId && layer.versionId
					? { path: `/project/${layer.projectId}/version/${layer.versionId}`, query }
					: undefined,
			canSwitchVersion: false,
		},
		disabledReason: disabled ? options.disabledText : undefined,
		overflowOptions: layerOverflowOptions(layer, options),
		status: layerStatus(layer, options),
		action: layerAction(layer, options),
	}
}
