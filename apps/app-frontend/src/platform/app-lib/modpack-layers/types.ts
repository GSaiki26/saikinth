import type { ContentItem } from '@modrinth/ui'

/** Where a modpack layer was imported from. */
export type PackLayerSourceType = 'modrinth' | 'local' | 'file'

/** Update state of a modpack layer. */
export type PackLayerSyncStatus =
	| 'up_to_date'
	| 'update_available'
	| 'pending'
	| 'applying'
	| 'needs_attention'
	| 'error'

/** Number of files a layer declares per content type. */
export type PackLayerCounts = Partial<
	Record<'mod' | 'datapack' | 'resourcepack' | 'shaderpack', number>
>

/** One modpack applied to an instance. Position 0 is the layer that owns the instance link. */
export interface PackLayer {
	id: string
	position: number
	sourceType: PackLayerSourceType
	name: string
	versionNumber: string | null
	projectId: string | null
	versionId: string | null
	localModpackId: string | null
	revision: number | null
	followUpdates: boolean
	syncStatus: PackLayerSyncStatus
	latestAvailable: string | null
	iconUrl: string | null
	counts: PackLayerCounts
	overrideCount: number
}

/** How an installed file relates to the layer that declares it. */
export type PackLayerContentProvenance = 'pack' | 'resolved' | 'override'

/** A file declared by a modpack layer. */
export type PackLayerContentItem = ContentItem & { provenance: PackLayerContentProvenance }

/** Where to import a modpack layer from. */
export type PackLayerSource =
	| { type: 'modrinth'; projectId: string; versionId: string }
	| { type: 'local'; localModpackId: string; revision?: number }
	| { type: 'file'; path: string }

/** A file several layers provide that could not be resolved automatically. */
export interface PackConflict {
	projectId: string | null
	path: string
	title: string | null
	options: {
		layerId: string
		versionId: string | null
		versionNumber: string | null
		sha1: string
	}[]
}

/** Dry run of a layer import or update. Its `planId` is passed back to apply it. */
export interface PackLayerPlan {
	planId: string
	add: number
	replace: number
	remove: number
	autoResolved: { projectId: string; versionId: string }[]
	conflicts: PackConflict[]
	incompatible: { reason: 'game_version' | 'loader'; expected: string; found: string } | null
}

/** The option picked for one conflict: a Modrinth version, or the file of one layer. */
export interface ConflictChoice {
	projectId: string | null
	path: string
	versionId?: string
	layerId?: string
}

/** A modpack kept by the app that instances can import and follow. */
export interface LocalModpackSummary {
	id: string
	name: string
	latestRevision: number
	sourceInstanceId: string | null
	gameVersion: string
	loader: string
}

/** Argument of `local_modpack_publish`. Without `localModpackId` a new pack is created. */
export interface LocalModpackPublishRequest {
	instanceId: string
	localModpackId?: string
	name: string
	versionNumber: string
	included: string[]
	excluded: string[]
}

/** The pack and revision a publish created. */
export interface LocalModpackRevision {
	id: string
	revision: number
}

/** A layer applied from a local modpack revision. */
export interface LocalModpackLayerUser {
	instanceId: string
	instanceName: string
	layerId: string
}

/** A revision of a local modpack with the layers applied from it. */
export interface LocalModpackRevisionSummary {
	revision: number
	versionNumber: string
	/** RFC 3339 timestamp. */
	created: string
	gameVersion: string
	loader: string
	loaderVersion: string | null
	usedBy: LocalModpackLayerUser[]
}

/** The export selection a local modpack was last published with. */
export interface LocalModpackSelection {
	included: string[]
	excluded: string[]
}
