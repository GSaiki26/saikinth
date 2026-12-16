<script setup lang="ts">
import { CheckIcon, PowerIcon, SpinnerIcon } from '@modrinth/assets'
import {
	Button,
	Checkbox,
	defineMessages,
	injectNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { toError } from '@/helpers/errors'
import { instanceKeys } from '@/pages/instance/query-options'
import { enableLocalServerContent } from '@/platform/app-lib/local-servers/commands'
import type { DisabledClientOnlyContent } from '@/platform/app-lib/local-servers/types'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const queryClient = useQueryClient()

const messages = defineMessages({
	header: {
		id: 'app.local-server.disabled-client-only.header',
		defaultMessage: 'Client-only mods disabled',
	},
	description: {
		id: 'app.local-server.disabled-client-only.description',
		defaultMessage:
			'{count, plural, one {# client-only mod was} other {# client-only mods were}} disabled because {count, plural, one {it does} other {they do}} not support servers. Re-enable a mod only if you know it works on a server.',
	},
	selectAll: {
		id: 'app.local-server.disabled-client-only.select-all',
		defaultMessage: 'Select all',
	},
	keepDisabled: {
		id: 'app.local-server.disabled-client-only.keep-disabled',
		defaultMessage: 'Keep disabled',
	},
	enableAll: {
		id: 'app.local-server.disabled-client-only.enable-all',
		defaultMessage: 'Re-enable all',
	},
	enableSelected: {
		id: 'app.local-server.disabled-client-only.enable-selected',
		defaultMessage: 'Re-enable selected',
	},
})

interface PendingPrompt {
	instanceId: string
	content: DisabledClientOnlyContent[]
}

const modal = ref<InstanceType<typeof NewModal>>()
const queue = ref<PendingPrompt[]>([])
const current = ref<PendingPrompt | null>(null)
const selected = ref(new Set<string>())
const submitting = ref(false)

const content = computed(() => current.value?.content ?? [])
const allSelected = computed(
	() => content.value.length > 0 && selected.value.size === content.value.length,
)

function label(item: DisabledClientOnlyContent) {
	return item.name ?? item.path
}

function toggle(path: string, value: boolean) {
	const next = new Set(selected.value)
	if (value) next.add(path)
	else next.delete(path)
	selected.value = next
}

function toggleAll(value: boolean) {
	selected.value = value ? new Set(content.value.map((item) => item.path)) : new Set()
}

function showNext() {
	const next = queue.value.shift()
	if (!next) return
	current.value = next
	selected.value = new Set()
	modal.value?.show()
}

/** Queues a prompt for the content a finished install job disabled on a local server. */
function enqueue(instanceId: string, disabled: DisabledClientOnlyContent[]) {
	if (disabled.length === 0) return
	queue.value.push({ instanceId, content: disabled })
	if (!current.value) showNext()
}

function handleHide() {
	current.value = null
	submitting.value = false
	showNext()
}

function hide() {
	modal.value?.hide()
}

async function enable(paths: string[]) {
	const prompt = current.value
	if (!prompt || paths.length === 0 || submitting.value) return

	submitting.value = true
	try {
		await enableLocalServerContent(prompt.instanceId, paths)
		await queryClient.invalidateQueries({ queryKey: instanceKeys.content(prompt.instanceId) })
		hide()
	} catch (error) {
		handleError(toError(error))
	} finally {
		submitting.value = false
	}
}

defineExpose({ enqueue })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="36rem"
		max-width="36rem"
		:on-hide="handleHide"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 leading-normal text-secondary">
				{{ formatMessage(messages.description, { count: content.length }) }}
			</p>
			<div class="flex flex-col gap-2 rounded-2xl border border-solid border-surface-5 p-3">
				<Checkbox
					:model-value="allSelected"
					:indeterminate="selected.size > 0 && !allSelected"
					:label="formatMessage(messages.selectAll)"
					label-class="font-semibold text-contrast"
					@update:model-value="toggleAll"
				/>
				<div class="flex max-h-72 flex-col gap-2 overflow-y-auto">
					<Checkbox
						v-for="item in content"
						:key="item.path"
						:model-value="selected.has(item.path)"
						:label="label(item)"
						@update:model-value="(value) => toggle(item.path, value)"
					/>
				</div>
			</div>
		</div>

		<template #actions>
			<div class="flex flex-wrap justify-end gap-2">
				<Button type="outlined" :disabled="submitting" @click="hide">
					<CheckIcon />
					{{ formatMessage(messages.keepDisabled) }}
				</Button>
				<Button
					type="outlined"
					:disabled="submitting"
					@click="enable(content.map((item) => item.path))"
				>
					<PowerIcon />
					{{ formatMessage(messages.enableAll) }}
				</Button>
				<Button
					type="colored"
					color="brand"
					:disabled="submitting || selected.size === 0"
					@click="enable([...selected])"
				>
					<SpinnerIcon v-if="submitting" class="animate-spin" />
					<PowerIcon v-else />
					{{ formatMessage(messages.enableSelected) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
