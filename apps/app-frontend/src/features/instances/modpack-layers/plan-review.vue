<script setup lang="ts">
import { Admonition, Combobox, type ComboboxOption, defineMessages, useVIntl } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import type {
	PackConflict,
	PackLayer,
	PackLayerPlan,
} from '@/platform/app-lib/modpack-layers/types'

import type { ConflictSelections } from './layer-plan'
import { projectTitlesQueryOptions } from './queries'

const props = defineProps<{
	plan: PackLayerPlan
	/** Layers of the instance, to name conflict options. */
	layers: PackLayer[]
	/** Name for options of a layer not applied yet. */
	pendingLayerName: string
	incompatibleHeader: string
}>()

const selections = defineModel<ConflictSelections>('selections', { required: true })

const { formatMessage } = useVIntl()

const messages = defineMessages({
	planSummary: {
		id: 'app.modpack-layers.import-modal.plan.summary',
		defaultMessage:
			'{add, plural, one {# file} other {# files}} added, {replace, plural, one {# file} other {# files}} replaced, {remove, plural, one {# file} other {# files}} removed.',
	},
	autoResolvedHeader: {
		id: 'app.modpack-layers.import-modal.plan.auto-resolved',
		defaultMessage:
			'{count, plural, one {# mod is} other {# mods are}} in more than one modpack and will use the newest version that fits:',
	},
	conflictsHeader: {
		id: 'app.modpack-layers.import-modal.plan.conflicts.header',
		defaultMessage: 'Choose which version to keep',
	},
	conflictsBody: {
		id: 'app.modpack-layers.import-modal.plan.conflicts.body',
		defaultMessage:
			'{count, plural, one {# file is} other {# files are}} provided differently by more than one modpack, and no version fits all of them.',
	},
	conflictPlaceholder: {
		id: 'app.modpack-layers.import-modal.plan.conflicts.placeholder',
		defaultMessage: 'Select which to keep',
	},
	incompatibleGameVersion: {
		id: 'app.modpack-layers.import-modal.plan.incompatible.game-version',
		defaultMessage: 'The instance uses Minecraft {expected}, but the modpack is for {found}.',
	},
	incompatibleLoader: {
		id: 'app.modpack-layers.import-modal.plan.incompatible.loader',
		defaultMessage: 'The instance uses {expected}, but the modpack is for {found}.',
	},
})

const autoResolvedIds = computed(() => [
	...new Set(props.plan.autoResolved.map((entry) => entry.projectId)),
])
const projectTitlesQuery = useQuery(
	computed(() => ({
		...projectTitlesQueryOptions(autoResolvedIds.value),
		enabled: autoResolvedIds.value.length > 0,
	})),
)
const autoResolvedTitles = computed(() =>
	autoResolvedIds.value.map((id) => projectTitlesQuery.data.value?.[id] ?? id),
)

const incompatibleText = computed(() => {
	const incompatible = props.plan.incompatible
	if (!incompatible) return null
	return formatMessage(
		incompatible.reason === 'game_version'
			? messages.incompatibleGameVersion
			: messages.incompatibleLoader,
		{ expected: incompatible.expected, found: incompatible.found },
	)
})

function layerName(layerId: string): string {
	return props.layers.find((layer) => layer.id === layerId)?.name ?? props.pendingLayerName
}

/**
 * Options the user can pick for a conflict. A project conflict is settled by a version, so options
 * without one are left out; a path conflict is settled by the layer whose file wins.
 */
function conflictOptions(conflict: PackConflict): ComboboxOption<number>[] {
	return conflict.options.flatMap((option, index) =>
		conflict.projectId && !option.versionId
			? []
			: [
					{
						value: index,
						label: option.versionNumber ?? option.sha1.slice(0, 12),
						subLabel: layerName(option.layerId),
					},
				],
	)
}

function select(conflictIndex: number, optionIndex: number) {
	selections.value = { ...selections.value, [conflictIndex]: optionIndex }
}
</script>

<template>
	<Admonition
		v-if="incompatibleText"
		type="critical"
		:header="incompatibleHeader"
		:body="incompatibleText"
	/>
	<template v-else>
		<p class="m-0 leading-normal text-primary">
			{{
				formatMessage(messages.planSummary, {
					add: plan.add,
					replace: plan.replace,
					remove: plan.remove,
				})
			}}
		</p>
		<div v-if="autoResolvedTitles.length > 0" class="flex flex-col gap-1">
			<span class="text-secondary">
				{{ formatMessage(messages.autoResolvedHeader, { count: autoResolvedTitles.length }) }}
			</span>
			<ul class="m-0 max-h-32 overflow-y-auto pl-5 text-primary">
				<li v-for="title in autoResolvedTitles" :key="title">{{ title }}</li>
			</ul>
		</div>
		<div v-if="plan.conflicts.length > 0" class="flex flex-col gap-3">
			<Admonition
				type="warning"
				:header="formatMessage(messages.conflictsHeader)"
				:body="formatMessage(messages.conflictsBody, { count: plan.conflicts.length })"
			/>
			<div
				v-for="(conflict, index) in plan.conflicts"
				:key="`${conflict.projectId ?? ''}:${conflict.path}`"
				class="flex flex-col gap-1"
			>
				<span class="truncate font-semibold text-contrast">
					{{ conflict.title ?? conflict.path }}
				</span>
				<Combobox
					:model-value="selections[index]"
					:options="conflictOptions(conflict)"
					:placeholder="formatMessage(messages.conflictPlaceholder)"
					@update:model-value="(value) => select(index, value)"
				/>
			</div>
		</div>
	</template>
</template>
