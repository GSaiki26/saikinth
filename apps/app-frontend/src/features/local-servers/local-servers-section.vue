<script setup lang="ts">
import { PlusIcon, ServerIcon } from '@modrinth/assets'
import { Button, defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, watch } from 'vue'

import { instanceListQueryOptions } from '@/features/instances/queries'
import LibrarySection from '@/features/library/pages/library-page/components/LibrarySection.vue'
import { toError } from '@/helpers/errors'

import { injectLocalServerActions } from './actions-context'
import { isLocalServer } from './local-server'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const localServerActions = injectLocalServerActions()

const messages = defineMessages({
	title: { id: 'app.local-servers.title', defaultMessage: 'Local servers' },
	emptyDescription: {
		id: 'app.local-servers.empty.description',
		defaultMessage:
			'Run a Minecraft server on this computer to play with friends on your network, or to test mods before adding them to a hosted server.',
	},
	create: { id: 'app.local-servers.create', defaultMessage: 'Create local server' },
})

const instancesQuery = useQuery(instanceListQueryOptions())
const localServers = computed(() => (instancesQuery.data.value ?? []).filter(isLocalServer))

watch(instancesQuery.error, (error) => {
	if (error) handleError(toError(error))
})
</script>

<template>
	<div class="px-6 pt-6">
		<LibrarySection
			v-if="localServers.length > 0"
			:instances="localServers"
			:shared-instances="[]"
			scope="local-servers"
		/>
		<section
			v-else-if="instancesQuery.isSuccess.value"
			class="flex flex-col gap-3 rounded-2xl border border-solid border-surface-5 bg-surface-3 p-5"
		>
			<div class="flex items-center gap-3">
				<ServerIcon class="size-6 shrink-0 text-secondary" aria-hidden="true" />
				<h2 class="m-0 text-xl font-semibold text-contrast">{{ formatMessage(messages.title) }}</h2>
			</div>
			<p class="m-0 leading-normal text-secondary">
				{{ formatMessage(messages.emptyDescription) }}
			</p>
			<div>
				<Button type="colored" color="brand" @click="localServerActions.create()">
					<PlusIcon />
					{{ formatMessage(messages.create) }}
				</Button>
			</div>
		</section>
	</div>
</template>
