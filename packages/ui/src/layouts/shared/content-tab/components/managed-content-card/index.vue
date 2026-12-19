<script setup lang="ts">
import { EyeIcon, MoreVerticalIcon, SpinnerIcon, WrenchIcon } from '@modrinth/assets'
import { computed } from 'vue'

import AutoLink from '#ui/components/base/AutoLink.vue'
import Avatar from '#ui/components/base/Avatar.vue'
import {
	Button,
	type ButtonMenuOption,
	IconButton,
	TeleportOverflowMenu,
} from '#ui/components/base/buttons'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { commonMessages } from '#ui/utils/common-messages'

import type {
	ManagedContentAction,
	ManagedContentCardData,
	ManagedContentStatus,
} from '../../types'
import ManagedContentCardFooter from './managed-content-card-footer.vue'
import ManagedContentCardSummary from './managed-content-card-summary.vue'

const props = withDefaults(
	defineProps<{
		data: ManagedContentCardData
		disabled?: boolean
		disabledText?: string
		showViewContent?: boolean
		showSettings?: boolean
		showPrimaryAction?: boolean
		overflowOptions?: ButtonMenuOption[]
		status?: ManagedContentStatus
		action?: ManagedContentAction
	}>(),
	{
		disabled: false,
		disabledText: undefined,
		showViewContent: false,
		showSettings: false,
		showPrimaryAction: false,
		overflowOptions: undefined,
		status: undefined,
		action: undefined,
	},
)

const emit = defineEmits<{
	'view-content': []
	settings: []
	'primary-action': [event: MouseEvent]
	'prefetch-view-content': []
	'prefetch-primary-action': []
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	modpackContent: {
		id: 'content.managed-card.modpack-content',
		defaultMessage: 'Modpack content',
	},
	sharedContent: {
		id: 'content.managed-card.shared-content',
		defaultMessage: 'Shared content',
	},
	viewContent: {
		id: 'content.managed-card.view-content',
		defaultMessage: 'View content',
	},
	settings: {
		id: 'content.managed-card.settings',
		defaultMessage: 'Installation settings',
	},
})

const isExternalManagerLink = computed(
	() => typeof props.data.manager.link === 'string' && props.data.manager.link.startsWith('http'),
)

const STATUS_TONE_CLASSES: Record<ManagedContentStatus['tone'], string> = {
	brand: 'bg-brand-highlight text-brand',
	orange: 'bg-highlight-orange text-orange',
	red: 'bg-highlight-red text-red',
	blue: 'bg-highlight-blue text-brand-blue',
}

const title = computed(() =>
	formatMessage(props.data.kind === 'modpack' ? messages.modpackContent : messages.sharedContent),
)
</script>

<template>
	<section
		class="card-surface @container overflow-hidden rounded-[20px] bg-transparent shadow-[0_1px_1px_rgba(0,0,0,0.12)]"
		:aria-busy="disabled || undefined"
	>
		<div
			class="flex min-h-[94px] flex-wrap items-center justify-between gap-4 bg-surface-3 px-[18px] py-4"
		>
			<div class="flex min-w-[min(22rem,100%)] flex-[999_1_0%] items-center gap-4 pl-0.5">
				<AutoLink
					v-if="data.kind === 'modpack'"
					:to="data.manager.link"
					:target="isExternalManagerLink ? '_blank' : undefined"
					:rel="isExternalManagerLink ? 'noopener noreferrer' : undefined"
					class="shrink-0"
				>
					<Avatar
						:src="data.manager.iconUrl"
						:alt="data.manager.name"
						size="4rem"
						:tint-by="data.manager.name"
						no-shadow
					/>
				</AutoLink>
				<div class="flex min-w-0 flex-1 flex-col gap-1.5">
					<div class="flex min-w-0 flex-wrap items-center gap-2">
						<h2 class="m-0 text-2xl font-semibold leading-8 text-contrast">{{ title }}</h2>
						<span
							v-if="status"
							v-tooltip="status.tooltip"
							class="inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-xs font-semibold"
							:class="[STATUS_TONE_CLASSES[status.tone], { 'cursor-help': status.tooltip }]"
							:tabindex="status.tooltip ? 0 : undefined"
						>
							<SpinnerIcon v-if="status.busy" class="size-3 animate-spin" aria-hidden="true" />
							{{ status.label }}
						</span>
					</div>
					<ManagedContentCardSummary :summary="data.summary" :installing="data.installing" />
				</div>
			</div>

			<div
				v-if="showViewContent || showSettings || overflowOptions?.length"
				class="flex grow items-center gap-2"
			>
				<Button
					v-if="showViewContent"
					type="base"
					size="lg"
					:disabled="disabled"
					class="grow"
					@click="emit('view-content')"
					@mouseenter="emit('prefetch-view-content')"
					@focus="emit('prefetch-view-content')"
				>
					<EyeIcon aria-hidden="true" />
					{{ formatMessage(messages.viewContent) }}
				</Button>
				<IconButton
					v-if="showSettings"
					v-tooltip="formatMessage(messages.settings)"
					type="outlined"
					size="lg"
					:disabled="disabled"
					:label="formatMessage(messages.settings)"
					@click="emit('settings')"
				>
					<WrenchIcon aria-hidden="true" />
				</IconButton>
				<TeleportOverflowMenu
					v-if="overflowOptions?.length"
					type="outlined"
					size="lg"
					:label="formatMessage(commonMessages.moreOptionsButton)"
					:options="overflowOptions"
					:disabled="disabled"
				>
					<MoreVerticalIcon aria-hidden="true" />
				</TeleportOverflowMenu>
			</div>
		</div>

		<div class="h-px bg-surface-4" />

		<ManagedContentCardFooter
			:data="data"
			:disabled="disabled"
			:disabled-text="disabledText"
			:show-primary-action="showPrimaryAction"
			:action="action"
			@primary-action="emit('primary-action', $event)"
			@prefetch-primary-action="emit('prefetch-primary-action')"
		/>
	</section>
</template>
