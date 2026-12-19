import type { ContentItem } from '@modrinth/ui'

import { isManagedInstanceContent } from '@/composables/instances/use-managed-content-policy'
import type { GameInstance } from '@/helpers/types'

/** Instance fields the removal rules read. */
export type RemovalInstance = Pick<
	GameInstance,
	'install_stage' | 'content_locked' | 'shared_instance' | 'link'
>

const SHARED_SOURCE_KINDS = new Set(['server_project', 'shared_instance'])

/**
 * Whether the Content tab lists the item under the shared/server managed card instead of the
 * content list, where it can't be deleted.
 */
function isSharedManagedContent(instance: RemovalInstance, item: ContentItem) {
	if (instance.shared_instance?.role === 'owner') return false
	const linkType = instance.link?.type
	const hasSharedManagedContent =
		!!instance.shared_instance ||
		linkType === 'server_project' ||
		linkType === 'server_project_modpack'
	return hasSharedManagedContent && SHARED_SOURCE_KINDS.has(item.source_kind ?? '')
}

/**
 * Whether the Content tab would offer a plain delete for the item. Synced packs are excluded: the
 * Content tab asks whether to delete them here or everywhere, which only it can do.
 */
function canRemoveItem(instance: RemovalInstance, item: ContentItem) {
	return (
		!!item.file_path &&
		!item.synced_pack &&
		!isManagedInstanceContent(instance, item) &&
		!isSharedManagedContent(instance, item)
	)
}

/**
 * Groups the instance's content (the Content tab list, which already leaves out modpack files) by
 * project, keeping only projects whose every file can be removed. Nothing is removable while the
 * instance is installing.
 */
export function removableContentByProject(
	instance: RemovalInstance,
	items: ContentItem[],
): Map<string, ContentItem[]> {
	const removable = new Map<string, ContentItem[]>()
	if (instance.install_stage !== 'installed') return removable

	const blocked = new Set<string>()
	for (const item of items) {
		const projectId = item.project?.id
		if (!projectId) continue
		if (!canRemoveItem(instance, item)) {
			blocked.add(projectId)
			continue
		}
		removable.set(projectId, [...(removable.get(projectId) ?? []), item])
	}
	for (const projectId of blocked) removable.delete(projectId)

	return removable
}
