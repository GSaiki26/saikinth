<script setup lang="ts">
import { DownloadIcon, SpinnerIcon, TrashIcon } from '@modrinth/assets'
import {
	defineMessages,
	IconButton,
	injectNotificationManager,
	useFormatDateTime,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, watch } from 'vue'

import { toError } from '@/helpers/errors'
import type { LocalModpackRevisionSummary } from '@/platform/app-lib/modpack-layers/types'

import { localModpackRevisionsQueryOptions } from './queries'

const props = defineProps<{
	localModpackId: string
	/** Revision being exported, which shows a spinner on its row. */
	exportingRevision: number | null
	disabled: boolean
}>()

const emit = defineEmits<{
	export: [revision: LocalModpackRevisionSummary]
	delete: [revision: LocalModpackRevisionSummary]
}>()

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const formatDate = useFormatDateTime({ year: 'numeric', month: 'short', day: 'numeric' })

const messages = defineMessages({
	title: {
		id: 'app.modpack-layers.local-modpacks.revisions.title',
		defaultMessage: 'Revision {revision} · {version}',
	},
	details: {
		id: 'app.modpack-layers.local-modpacks.revisions.details',
		defaultMessage: '{date} · {gameVersion} {loader}',
	},
	usedBy: {
		id: 'app.modpack-layers.local-modpacks.revisions.used-by',
		defaultMessage:
			'{count, plural, =0 {Not used by any instance} one {Used by # instance} other {Used by # instances}}',
	},
	exportRevision: {
		id: 'app.modpack-layers.local-modpacks.revisions.export',
		defaultMessage: 'Export revision {revision} to a file',
	},
	deleteRevision: {
		id: 'app.modpack-layers.local-modpacks.revisions.delete',
		defaultMessage: 'Delete revision {revision}',
	},
	empty: {
		id: 'app.modpack-layers.local-modpacks.revisions.empty',
		defaultMessage: 'This modpack has no revisions.',
	},
})

const revisionsQuery = useQuery(
	computed(() => localModpackRevisionsQueryOptions(props.localModpackId)),
)
const revisions = computed(() => revisionsQuery.data.value ?? [])

watch(revisionsQuery.error, (error) => {
	if (error) handleError(toError(error))
})

function instanceNames(revision: LocalModpackRevisionSummary) {
	return [...new Set(revision.usedBy.map((user) => user.instanceName))].join(', ')
}

function instanceCount(revision: LocalModpackRevisionSummary) {
	return new Set(revision.usedBy.map((user) => user.instanceId)).size
}

function loaderLabel(revision: LocalModpackRevisionSummary) {
	return revision.loaderVersion ? `${revision.loader} ${revision.loaderVersion}` : revision.loader
}
</script>

<template>
	<div v-if="revisionsQuery.isLoading.value" class="flex justify-center p-2">
		<SpinnerIcon class="size-5 animate-spin text-secondary" />
	</div>
	<p v-else-if="revisions.length === 0" class="m-0 px-1 text-sm text-secondary">
		{{ formatMessage(messages.empty) }}
	</p>
	<ul v-else class="m-0 flex list-none flex-col gap-1 p-0">
		<li
			v-for="revision in revisions"
			:key="revision.revision"
			class="flex items-center gap-3 rounded-xl bg-surface-3 px-3 py-2"
		>
			<div class="flex min-w-0 flex-1 flex-col">
				<span class="truncate text-sm font-semibold text-contrast">
					{{
						formatMessage(messages.title, {
							revision: revision.revision,
							version: revision.versionNumber,
						})
					}}
				</span>
				<span class="truncate text-sm text-secondary">
					{{
						formatMessage(messages.details, {
							date: formatDate(revision.created),
							gameVersion: revision.gameVersion,
							loader: loaderLabel(revision),
						})
					}}
				</span>
				<span
					v-tooltip="revision.usedBy.length > 0 ? instanceNames(revision) : undefined"
					class="w-fit truncate text-sm text-secondary"
					:class="{ 'cursor-help': revision.usedBy.length > 0 }"
					:tabindex="revision.usedBy.length > 0 ? 0 : undefined"
				>
					{{ formatMessage(messages.usedBy, { count: instanceCount(revision) }) }}
				</span>
			</div>
			<IconButton
				v-tooltip="formatMessage(messages.exportRevision, { revision: revision.revision })"
				type="quiet"
				:label="formatMessage(messages.exportRevision, { revision: revision.revision })"
				:disabled="disabled"
				@click="emit('export', revision)"
			>
				<SpinnerIcon v-if="exportingRevision === revision.revision" class="animate-spin" />
				<DownloadIcon v-else />
			</IconButton>
			<IconButton
				v-tooltip="formatMessage(messages.deleteRevision, { revision: revision.revision })"
				type="quiet"
				:label="formatMessage(messages.deleteRevision, { revision: revision.revision })"
				:disabled="disabled"
				@click="emit('delete', revision)"
			>
				<TrashIcon />
			</IconButton>
		</li>
	</ul>
</template>
