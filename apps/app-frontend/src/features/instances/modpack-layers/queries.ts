import type { AbstractModrinthClient, Labrinth } from '@modrinth/api-client'
import { queryOptions } from '@tanstack/vue-query'

import { get_project_many, get_project_versions } from '@/helpers/cache.js'
import type { CacheBehaviour } from '@/helpers/types'
import {
	getModpackLayerContent,
	listLocalModpackRevisions,
	listLocalModpacks,
	listModpackLayers,
} from '@/platform/app-lib/modpack-layers/commands'

export const modpackLayerKeys = {
	all: ['modpack-layers'] as const,
	instance: (instanceId: string) => [...modpackLayerKeys.all, instanceId] as const,
	list: (instanceId: string) => [...modpackLayerKeys.instance(instanceId), 'list'] as const,
	contents: (instanceId: string) => [...modpackLayerKeys.instance(instanceId), 'content'] as const,
	content: (instanceId: string, layerId: string) =>
		[...modpackLayerKeys.contents(instanceId), layerId] as const,
}

export function modpackLayersQueryOptions(instanceId: string) {
	return queryOptions({
		queryKey: modpackLayerKeys.list(instanceId),
		networkMode: 'always',
		queryFn: () => listModpackLayers(instanceId),
		staleTime: 30_000,
	})
}

export function modpackLayerContentQueryOptions(
	instanceId: string,
	layerId: string,
	cacheBehaviour?: CacheBehaviour,
) {
	return queryOptions({
		queryKey: modpackLayerKeys.content(instanceId, layerId),
		networkMode: 'always',
		queryFn: () => getModpackLayerContent(instanceId, layerId, cacheBehaviour),
		staleTime: 30_000,
	})
}

export const localModpackKeys = {
	all: ['local-modpacks'] as const,
	list: () => [...localModpackKeys.all, 'list'] as const,
	revisions: (localModpackId: string) =>
		[...localModpackKeys.all, 'revisions', localModpackId] as const,
}

export function localModpacksQueryOptions() {
	return queryOptions({
		queryKey: localModpackKeys.list(),
		networkMode: 'always',
		queryFn: listLocalModpacks,
		staleTime: 30_000,
		retry: false,
	})
}

/** A kept modpack's revisions, newest first, with the layers applied from each. */
export function localModpackRevisionsQueryOptions(localModpackId: string) {
	return queryOptions({
		queryKey: localModpackKeys.revisions(localModpackId),
		networkMode: 'always',
		queryFn: () => listLocalModpackRevisions(localModpackId),
		staleTime: 30_000,
		retry: false,
	})
}

export const modrinthModpackKeys = {
	search: (query: string, gameVersion: string, loader: string) =>
		['modpack-layers', 'modrinth-search', gameVersion, loader, query] as const,
	versions: (projectId: string) => ['modpack-layers', 'modrinth-versions', projectId] as const,
	titles: (projectIds: readonly string[]) =>
		['modpack-layers', 'project-titles', ...projectIds] as const,
}

const MODRINTH_SEARCH_LIMIT = 20

/** Modrinth modpacks for the instance's game version and loader, matching `query`. */
export function modrinthModpackSearchQueryOptions(
	client: AbstractModrinthClient,
	query: string,
	gameVersion: string,
	loader: string,
) {
	const facets = [['project_type:modpack'], [`versions:${gameVersion}`]]
	if (loader !== 'vanilla') facets.push([`categories:${loader}`])

	return queryOptions({
		queryKey: modrinthModpackKeys.search(query, gameVersion, loader),
		queryFn: () =>
			client.labrinth.projects_v2.search({
				query: query || undefined,
				facets,
				index: 'relevance',
				limit: MODRINTH_SEARCH_LIMIT,
			}),
		staleTime: 60_000,
	})
}

/** All versions of a Modrinth project, from the app cache. */
export function modrinthProjectVersionsQueryOptions(projectId: string) {
	return queryOptions({
		queryKey: modrinthModpackKeys.versions(projectId),
		networkMode: 'always',
		queryFn: async (): Promise<Labrinth.Versions.v2.Version[]> =>
			(await get_project_versions(projectId)) ?? [],
		staleTime: 60_000,
	})
}

/** Titles of Modrinth projects by id, from the app cache. */
export function projectTitlesQueryOptions(projectIds: readonly string[]) {
	return queryOptions({
		queryKey: modrinthModpackKeys.titles(projectIds),
		networkMode: 'always',
		queryFn: async (): Promise<Record<string, string>> => {
			const projects: { id: string; title: string }[] =
				(await get_project_many([...projectIds])) ?? []
			return Object.fromEntries(projects.map((project) => [project.id, project.title]))
		},
		staleTime: 60_000,
	})
}
