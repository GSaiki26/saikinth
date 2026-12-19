import type { GameInstance } from '@/helpers/types'
import type { LocalServerLoader, LocalServerState } from '@/platform/app-lib/local-servers/types'

/** Loaders a local server can run. Quilt has no server launcher in the app. */
export const LOCAL_SERVER_LOADERS: readonly LocalServerLoader[] = [
	'vanilla',
	'fabric',
	'forge',
	'neoforge',
]

/** Shown in the EULA prompt before a server can start for the first time. */
export const MINECRAFT_EULA_URL = 'https://aka.ms/MinecraftEULA'

/** Backend error codes the frontend reacts to. Other codes surface their message as-is. */
export const LOCAL_SERVER_ERROR_CODES = {
	eulaNotAccepted: 'local_server_eula_not_accepted',
	alreadyRunning: 'local_server_already_running',
	notRunning: 'local_server_not_running',
	invalidServerProperty: 'invalid_server_property',
	invalidImage: 'invalid_image',
	invalidPlayerName: 'invalid_player_name',
	invalidIp: 'invalid_ip',
	playerNotFound: 'player_not_found',
	playerLookupFailed: 'player_lookup_failed',
	invalidServerAddress: 'invalid_server_address',
	invalidOpLevel: 'invalid_op_level',
} as const

/**
 * Server list holding the shared address. The local server's publish review ticks it by default so
 * members get the server listed; sharing it replaces their own server list in that instance.
 */
export const LOCAL_SERVER_SHARED_SERVERS_FILE = 'servers.dat'

/** Image types `local_server_set_icon` converts to `server-icon.png`. */
export const SERVER_ICON_EXTENSIONS = ['png', 'jpg', 'jpeg', 'webp', 'gif', 'ico'] as const

/** Operator permission levels, lowest first. Minecraft gives new operators level 4. */
export const OPERATOR_LEVELS = [1, 2, 3, 4] as const

/** Whether `name` is a valid Minecraft Java player name: 1 to 16 letters, digits or underscores. */
export function isValidPlayerName(name: string): boolean {
	return /^[A-Za-z0-9_]{1,16}$/.test(name)
}

/**
 * Whether an instance is a local server rather than a client. Not the same as a "server instance",
 * which is a client instance linked to a remote server project.
 */
export function isLocalServer(instance: Pick<GameInstance, 'kind'> | null | undefined): boolean {
	return instance?.kind === 'local_server'
}

/** Narrows a loader name to one a local server can run. */
export function isLocalServerLoader(loader: string): loader is LocalServerLoader {
	return (LOCAL_SERVER_LOADERS as readonly string[]).includes(loader)
}

/** Whether the server process exists, including while it starts up or shuts down. */
export function isLocalServerActive(state: LocalServerState | null | undefined): boolean {
	return state === 'starting' || state === 'running' || state === 'stopping'
}

/** The `code` of an error returned by an app-lib command, when it has one. */
export function getAppLibErrorCode(error: unknown): string | null {
	if (error && typeof error === 'object' && 'code' in error) {
		const code = (error as { code: unknown }).code
		return typeof code === 'string' ? code : null
	}
	return null
}
