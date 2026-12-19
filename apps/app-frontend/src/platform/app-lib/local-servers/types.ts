import type { IconConfig } from '@modrinth/api-client'

import type { DisabledClientOnlyContent } from '@/generated/app-events/DisabledClientOnlyContent'
import type { LocalServerState } from '@/generated/app-events/LocalServerState'
import type { LocalServerStatus } from '@/generated/app-events/LocalServerStatus'
import type { InstallJobSnapshot } from '@/helpers/install'

export type { DisabledClientOnlyContent, LocalServerState, LocalServerStatus }

/** Loaders the local-server backend can install and launch. */
export type LocalServerLoader = 'vanilla' | 'fabric' | 'forge' | 'neoforge'

/** Argument of `local_server_create`. A `null` loader version picks the recommended one. */
export interface LocalServerCreateRequest {
	name: string
	gameVersion: string
	loader: LocalServerLoader
	loaderVersion?: string | null
	iconPath?: string | null
	iconConfig?: IconConfig | null
}

/** One `key=value` entry of `server.properties`. */
export interface ServerProperty {
	key: string
	value: string
}

export interface ServerProperties {
	/** Whether `server.properties` exists. When it does not, `properties` holds Minecraft's defaults. */
	exists: boolean
	properties: ServerProperty[]
}

export interface ServerPropertiesWrite {
	properties: ServerProperty[]
	/** The server is running and only picks up the change after a restart. */
	restart_required: boolean
}

/** Result of `local_server_duplicate_from_instance`. */
export interface LocalServerDuplicate {
	job: InstallJobSnapshot
	/** Content paths of the source instance that are copied to the server. */
	included_content: string[]
	/** Mods copied disabled because their project does not support servers. */
	disabled_client_only: DisabledClientOnlyContent[]
	/** Copied content whose server support could not be verified. It stays enabled. */
	unknown_metadata: string[]
	/** Resource packs and shaders of the source instance, which are not copied. */
	skipped_content: string[]
	/** Folders copied as they are. */
	copied_folders: string[]
	/** Kinds of client data that are never copied. */
	skipped_categories: string[]
}

/** Access lists a local server keeps next to `server.properties`. */
export type AccessListKind = 'whitelist' | 'ops' | 'banned_players' | 'banned_ips'

/** A player on the whitelist. */
export interface AccessPlayer {
	uuid: string
	name: string
}

/** A server operator. `level` is Minecraft's permission level, 1 to 4. */
export interface AccessOp {
	uuid: string
	name: string
	level: number
	bypasses_player_limit: boolean
}

/** A banned player. Dates are the strings Minecraft stores in `banned-players.json`. */
export interface AccessBannedPlayer {
	uuid: string
	name: string
	created: string
	source: string
	expires: string
	reason: string
}

/** A banned IP address. Dates are the strings Minecraft stores in `banned-ips.json`. */
export interface AccessBannedIp {
	ip: string
	created: string
	source: string
	expires: string
	reason: string
}

export interface LocalServerAccessLists {
	whitelist: AccessPlayer[]
	ops: AccessOp[]
	banned_players: AccessBannedPlayer[]
	banned_ips: AccessBannedIp[]
	/**
	 * The change was sent to the running server as a console command, which has not written its
	 * files yet. The lists may not include it until they are read again.
	 */
	pending: boolean
}

/** Entry for `local_server_access_add`. `ip` is for `banned_ips`; `name` for every other list. */
export interface AccessListAdd {
	kind: AccessListKind
	name?: string | null
	ip?: string | null
	/** Operator permission level, 1 to 4. Only for `ops`. */
	level?: number | null
	/** Only for `banned_players` and `banned_ips`. */
	reason?: string | null
}

/**
 * Entry for `local_server_access_remove`. `key` is the IP for `banned_ips`; for every other list a
 * player name, a player UUID (with or without hyphens) or the entry's stored name.
 */
export interface AccessListRemove {
	kind: AccessListKind
	key: string
}
