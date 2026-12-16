<script setup lang="ts">
import { DownloadIcon, ServerStackIcon } from '@modrinth/assets'
import { Button, defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'

import { openExternalUrl } from '@/platform/external-links'
import { useRootBreadcrumb } from '@/shared/breadcrumbs'

/** In-app updates are disabled in this fork; updates come from the GitHub releases page. */
const RELEASES_URL = 'https://github.com/GSaiki26/saikinth/releases'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	title: {
		id: 'app.hosting.update-required.title-v2',
		defaultMessage: 'Saikinth update required',
	},
	description: {
		id: 'app.hosting.update-required.description-v2',
		defaultMessage: 'You need to update Saikinth to use Modrinth Hosting',
	},
	downloadToUpdate: {
		id: 'app.hosting.update-required.download',
		defaultMessage: 'Download to update',
	},
})

useRootBreadcrumb({
	slot: 'root',
	id: 'servers',
	label: 'Hosting',
	to: '/hosting/manage/',
	visual: { type: 'icon', component: ServerStackIcon },
})

function handleUpdateClick() {
	openExternalUrl(RELEASES_URL).catch(handleError)
}
</script>

<template>
	<div class="box-border flex min-h-full items-center justify-center p-4">
		<div class="relative mx-auto w-full max-w-xl">
			<div
				class="card-surface relative flex flex-col gap-5 rounded-lg border-0 bg-bg-raised p-7 shadow-lg"
			>
				<div
					class="absolute left-0 top-0 h-px w-full bg-gradient-to-r from-transparent via-green-500 to-transparent opacity-40"
					style="
						background: linear-gradient(
							to right,
							transparent 2rem,
							var(--color-green) calc(100% - 13rem),
							var(--color-green) calc(100% - 5rem),
							transparent calc(100% - 2rem)
						);
					"
				></div>

				<div class="flex flex-col gap-5">
					<h1 class="m-0 text-3xl font-extrabold">
						{{ formatMessage(messages.title) }}
					</h1>
					<p class="m-0 text-lg">
						{{ formatMessage(messages.description) }}
					</p>
					<Button type="colored" color="brand" @click="handleUpdateClick">
						<DownloadIcon />
						<span>{{ formatMessage(messages.downloadToUpdate) }}</span>
					</Button>
				</div>
			</div>
		</div>
	</div>
</template>
