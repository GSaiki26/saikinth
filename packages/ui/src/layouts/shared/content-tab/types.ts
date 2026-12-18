import type { Labrinth } from '@modrinth/api-client'
import type { Component } from 'vue'
import type { RouteLocationRaw } from 'vue-router'

import type { ButtonMenuOption } from '#ui/components/base/buttons'

export type ContentCardProject = Pick<
	Labrinth.Projects.v2.Project,
	'id' | 'slug' | 'title' | 'icon_url'
> &
	Partial<Pick<Labrinth.Projects.v2.Project, 'license' | 'categories' | 'additional_categories'>>

export type ContentCardVersion = Pick<Labrinth.Versions.v2.Version, 'id' | 'version_number'> & {
	file_name: string
	date_published?: string
}

export interface ContentOwner {
	id: string
	name: string
	avatar_url?: string
	type: 'user' | 'organization'
	link?: string | RouteLocationRaw | (() => void)
}

export interface ContentSource {
	project: ContentCardProject
	link?: string | RouteLocationRaw | (() => void)
	/** Text shown before the source project, like "Provided by". */
	label?: string
}

export type ClientWarningType = 'retained' | 'depends' | 'environment'
export type ContentWarningType = ClientWarningType | 'server-only' | 'unknown-environment'

export type ContentSourceKind =
	| 'local'
	| 'modrinth_modpack'
	| 'server_project'
	| 'modrinth_hosting'
	| 'imported_modpack'
	| 'shared_instance'

/**
 * How an installed file relates to the instance's modpack layers: declared by a layer (`pack`), a
 * version picked to resolve a collision between layers (`resolved`), or a layer file whose contents
 * were changed locally (`override`). Absent when no layer declares the file.
 */
export type ContentProvenance = 'pack' | 'resolved' | 'override'

export interface ContentActionWarning {
	admonitionHeader: string
	admonitionBody: string
	actionLabel: string
}

export interface EmbeddedContentMetadata {
	name?: string | null
	version?: string | null
	icon_path?: string | null
	icon_url?: string | null
}

export type ContentSide = 'server' | 'player'

export interface ContentEnabledForState {
	server: boolean
	player: boolean
	locked: boolean
	lockedTooltip?: string
	disabledSides?: ContentSide[]
	warningTooltip?: string | null
	warningKind?: ContentWarningType | null
}

export interface ContentCardEmbeddedIcon {
	queryKey: readonly unknown[]
	queryFn: () => Promise<Blob>
	fallbackUrl?: string | null
}

export interface ContentCardTableItem {
	id: string
	project: ContentCardProject
	projectType?: string
	projectLink?: string | RouteLocationRaw
	version?: ContentCardVersion
	versionLink?: string | RouteLocationRaw
	owner?: ContentOwner
	source?: ContentSource
	external?: boolean
	externalFile?: boolean
	overrideFile?: boolean
	/** The file differs from the version its modpack provides. */
	modified?: boolean
	enabled?: boolean
	locked?: boolean
	disabled?: boolean
	disabledTooltip?: string | null
	toggleDisabled?: boolean
	toggleDisabledTooltip?: string | null
	hideToggle?: boolean
	installing?: boolean
	installProgress?: number | null
	hasUpdate?: boolean
	isClientOnly?: boolean
	clientWarning?: ClientWarningType | null
	synced?: boolean
	syncUpdatePending?: boolean
	hideDelete?: boolean
	hideSwitchVersion?: boolean
	overflowOptions?: ButtonMenuOption[]
	enabledFor?: ContentEnabledForState
	embeddedIcon?: ContentCardEmbeddedIcon
}

export type ContentCardTableSortColumn = 'project' | 'version'
export type ContentCardTableSortDirection = 'asc' | 'desc'

export interface BulkOperationStatus {
	message?: string
	progress?: number
	total?: number
	waiting?: boolean
}

/** Content item returned from the app backend API - maps to ContentCardTableItem for display */
export interface ContentItem extends Omit<
	ContentCardTableItem,
	'id' | 'projectLink' | 'disabled' | 'overflowOptions'
> {
	id: string
	synced_pack?: {
		id: string
		instance_ids: string[]
		update_pending: boolean
	} | null
	file_name: string
	file_path?: string
	size?: number
	project_type: string
	has_update: boolean
	update_version_id: string | null
	date_added?: string
	environment?: Labrinth.Projects.v3.Environment
	pack_client_retained?: boolean
	pack_client_depends?: boolean
	installing?: boolean
	installProgress?: number | null
	source_kind?: ContentSourceKind | null
	external?: boolean
	external_url?: string
	embedded_metadata?: EmbeddedContentMetadata | null
	provenance?: ContentProvenance | null
}

export type ManagedContentProject = Pick<
	Labrinth.Projects.v2.Project,
	'id' | 'slug' | 'title' | 'icon_url'
> & {
	filename?: string | null
}

export type ManagedContentVersion = Pick<
	Labrinth.Versions.v2.Version,
	'id' | 'version_number' | 'date_published'
>

export type ManagedContentSummaryType = 'mod' | 'plugin' | 'datapack' | 'resourcepack' | 'shader'

export interface ManagedContentManager {
	name: string
	iconUrl?: string
	link?: string | RouteLocationRaw
}

export interface ManagedContentSummaryItem {
	type: ManagedContentSummaryType
	count: number
}

interface ManagedContentCardBase {
	manager: ManagedContentManager
	summary?: ManagedContentSummaryItem[]
	installing?: boolean
}

/** A short state shown as a pill next to a managed content card's title. */
export interface ManagedContentStatus {
	label: string
	tone: 'brand' | 'orange' | 'red' | 'blue'
	tooltip?: string
	/** Shows a spinner, for work in progress. */
	busy?: boolean
}

/** An action shown in a managed content card's footer instead of the context's primary action. */
export interface ManagedContentAction {
	label: string
	icon?: Component
	disabled?: boolean
	tooltip?: string
	run: (event: MouseEvent) => void
}

export type ManagedContentCardData =
	| (ManagedContentCardBase & {
			kind: 'modpack'
			versionNumber?: string
			versionLink?: string | RouteLocationRaw
			updatedAt?: string
			canSwitchVersion?: boolean
	  })
	| (ManagedContentCardBase & {
			kind: 'server' | 'shared-instance'
			syncedAt?: number
			updateAvailable: boolean
	  })
