import { invoke } from '@tauri-apps/api/core'

import type { InstallJobSnapshot } from '@/helpers/install'

import type {
	AccessListAdd,
	AccessListRemove,
	LocalServerAccessLists,
	LocalServerCreateRequest,
	LocalServerDuplicate,
	LocalServerStatus,
	ServerProperties,
	ServerPropertiesWrite,
	ServerProperty,
} from './types'

/** Starts an install job that creates a new local server instance. */
export function createLocalServer(request: LocalServerCreateRequest): Promise<InstallJobSnapshot> {
	return invoke('plugin:local-server|local_server_create', { request })
}

/**
 * Starts an install job that copies a client instance into a new local server. Mods whose project
 * does not support servers are copied disabled and listed in `disabled_client_only`. A `null` name
 * lets the backend derive one from the source instance.
 */
export function duplicateInstanceAsLocalServer(
	sourceInstanceId: string,
	name: string | null,
): Promise<LocalServerDuplicate> {
	return invoke('plugin:local-server|local_server_duplicate_from_instance', {
		sourceInstanceId,
		name,
	})
}

/**
 * Starts the server process. Rejects with `local_server_eula_not_accepted` until the EULA is
 * accepted and with `local_server_already_running` while it is active.
 */
export function startLocalServer(instanceId: string): Promise<LocalServerStatus> {
	return invoke('plugin:local-server|local_server_start', { instanceId })
}

/**
 * Sends `stop` and resolves once the process exited; the backend kills it after a timeout.
 * Rejects with `local_server_not_running` when it is not active.
 */
export function stopLocalServer(instanceId: string): Promise<LocalServerStatus> {
	return invoke('plugin:local-server|local_server_stop', { instanceId })
}

/** Kills the server process without a graceful shutdown. */
export function killLocalServer(instanceId: string): Promise<LocalServerStatus> {
	return invoke('plugin:local-server|local_server_kill', { instanceId })
}

/** Writes one console command line to the running server. Output arrives as `log` app events. */
export function sendLocalServerCommand(instanceId: string, command: string): Promise<null> {
	return invoke('plugin:local-server|local_server_send_command', { instanceId, command })
}

/** Current status; a server never started this session reports `stopped`. */
export function getLocalServerStatus(instanceId: string): Promise<LocalServerStatus> {
	return invoke('plugin:local-server|local_server_get_status', { instanceId })
}

/** Last known status of every local server started this session. */
export function listLocalServerStatuses(): Promise<LocalServerStatus[]> {
	return invoke('plugin:local-server|local_server_list_statuses')
}

/** Whether `eula.txt` of the server accepts the Minecraft EULA. */
export function getLocalServerEulaAccepted(instanceId: string): Promise<boolean> {
	return invoke('plugin:local-server|local_server_get_eula', { instanceId })
}

/** Writes `eula=true` to `eula.txt`. Only call after the user accepted the EULA. */
export function acceptLocalServerEula(instanceId: string): Promise<null> {
	return invoke('plugin:local-server|local_server_accept_eula', { instanceId })
}

/** Reads `server.properties` in file order. */
export function getLocalServerProperties(instanceId: string): Promise<ServerProperties> {
	return invoke('plugin:local-server|local_server_get_properties', { instanceId })
}

/**
 * Replaces `server.properties` with `properties`, keeping comments and the order of existing keys.
 * Keys left out are removed. Rejects with `invalid_server_property` for a value Minecraft would
 * not accept.
 */
export function setLocalServerProperties(
	instanceId: string,
	properties: ServerProperty[],
): Promise<ServerPropertiesWrite> {
	return invoke('plugin:local-server|local_server_set_properties', { instanceId, properties })
}

/**
 * Re-enables disabled content, such as the client-only mods of an install job. Stops at the first
 * path that cannot be enabled; earlier paths stay enabled. Resolves with the new content paths.
 */
export function enableLocalServerContent(instanceId: string, paths: string[]): Promise<string[]> {
	return invoke('plugin:local-server|local_server_enable_content', { instanceId, paths })
}

/** The server's `server-icon.png` as a PNG data URL, or `null` when it has none. */
export function getLocalServerIcon(instanceId: string): Promise<string | null> {
	return invoke('plugin:local-server|local_server_get_icon', { instanceId })
}

/**
 * Converts the image at `path` (PNG, JPEG, WebP, GIF or ICO) to a 64x64 `server-icon.png` and
 * resolves with its data URL. Rejects with `invalid_image` when the file cannot be read as an image.
 */
export function setLocalServerIcon(instanceId: string, path: string): Promise<string> {
	return invoke('plugin:local-server|local_server_set_icon', { instanceId, path })
}

/** Deletes the server's `server-icon.png`. */
export function removeLocalServerIcon(instanceId: string): Promise<null> {
	return invoke('plugin:local-server|local_server_remove_icon', { instanceId })
}

/** Reads the whitelist, operators and bans of the server. */
export function getLocalServerAccessLists(instanceId: string): Promise<LocalServerAccessLists> {
	return invoke('plugin:local-server|local_server_get_access_lists', { instanceId })
}

/**
 * Adds an entry to an access list and resolves with every list. A running server applies it through
 * the console and may report `pending`; a stopped one has its files edited, looking up the player
 * UUID. Rejects with `invalid_player_name`, `invalid_ip`, `player_not_found` or
 * `player_lookup_failed`.
 * While the server is stopping, the change waits for it to exit, so the call can take about 45 s.
 */
export function addLocalServerAccess(
	instanceId: string,
	entry: AccessListAdd,
): Promise<LocalServerAccessLists> {
	return invoke('plugin:local-server|local_server_access_add', { instanceId, entry })
}

/**
 * Removes an entry from an access list and resolves with every list; see `addLocalServerAccess`.
 * Rejects with `local_server_already_running` when the running server's console can't address the
 * entry (it has no valid player name).
 */
export function removeLocalServerAccess(
	instanceId: string,
	entry: AccessListRemove,
): Promise<LocalServerAccessLists> {
	return invoke('plugin:local-server|local_server_access_remove', { instanceId, entry })
}

/**
 * The address members of the server's shared instance join with, or `null` when it shares none.
 * Rejects with `not_local_server`.
 */
export function getLocalServerSharedAddress(instanceId: string): Promise<string | null> {
	return invoke('plugin:local-server|local_server_get_shared_address', { instanceId })
}

/**
 * Sets the address members join with (`host`, `host:port`, `[ipv6]` or `[ipv6]:port`), or stops
 * sharing one with `null`. Members get it with the next published version. Rejects with
 * `invalid_server_address`, `not_local_server` or `filesystem_error`.
 */
export function setLocalServerSharedAddress(
	instanceId: string,
	address: string | null,
): Promise<null> {
	return invoke('plugin:local-server|local_server_set_shared_address', { instanceId, address })
}
