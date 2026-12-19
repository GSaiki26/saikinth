import type { GameInstance } from '@/helpers/types'

/** Backend error codes of modpack layer commands. */
export const MODPACK_LAYER_ERROR_CODES = {
	incompatible: 'modpack_layer_incompatible',
	conflictUnresolved: 'modpack_layer_conflict_unresolved',
	selfImport: 'modpack_layer_self_import',
	planExpired: 'modpack_plan_expired',
	notAllowed: 'modpack_layer_not_allowed',
	localModpackInUseRunning: 'local_modpack_in_use_running',
	localModpackUsersChanged: 'local_modpack_users_changed',
	localModpackDeleteIncomplete: 'local_modpack_delete_incomplete',
} as const

const REMOTELY_MANAGED_LINKS = new Set([
	'server_project',
	'server_project_modpack',
	'modrinth_hosting',
])

/**
 * Whether the instance's content is managed in the app, so modpacks can be layered onto it or
 * exported from it. Content managed elsewhere (server projects, Modrinth Hosting, shared instances
 * the user doesn't own) is not.
 */
export function hasLocallyManagedContent(
	instance: Pick<GameInstance, 'link' | 'shared_instance'>,
): boolean {
	if (instance.link && REMOTELY_MANAGED_LINKS.has(instance.link.type)) return false
	return !instance.shared_instance || instance.shared_instance.role === 'owner'
}
