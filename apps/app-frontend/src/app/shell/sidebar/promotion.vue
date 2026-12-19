<script setup lang="ts">
import { ArrowBigUpDashIcon } from '@modrinth/assets'
import { defineMessages, useVIntl } from '@modrinth/ui'
import { useResizeObserver } from '@vueuse/core'
import { onMounted, onScopeDispose, ref, watch } from 'vue'

import { useSidebarSize } from '@/app/shell/sidebar/sidebar-size'
import { init_ads_window } from '@/helpers/ads.js'

const { formatMessage } = useVIntl()
const messages = defineMessages({
	upgradeToModrinthPlus: {
		id: 'app.nav.upgrade-to-modrinth-plus',
		defaultMessage: 'Upgrade to Modrinth+',
	},
})
const { adSize } = useSidebarSize()
const adsWrapper = ref<HTMLElement | null>(null)
const upgradeLink = ref<HTMLElement | null>(null)
const emit = defineEmits<{
	'upgrade-height': [height: number]
}>()

useResizeObserver(upgradeLink, () => {
	emit('upgrade-height', upgradeLink.value?.getBoundingClientRect().height ?? 0)
})

let devicePixelRatioWatcher: MediaQueryList | null = null

function initDevicePixelRatioWatcher() {
	if (devicePixelRatioWatcher) {
		devicePixelRatioWatcher.removeEventListener('change', updateAdPosition)
	}

	devicePixelRatioWatcher = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
	devicePixelRatioWatcher.addEventListener('change', updateAdPosition)
}

onMounted(() => {
	updateAdPosition()

	window.addEventListener('resize', updateAdPosition)
	initDevicePixelRatioWatcher()
})

onScopeDispose(() => {
	window.removeEventListener('resize', updateAdPosition)
	devicePixelRatioWatcher?.removeEventListener('change', updateAdPosition)
})

watch(adSize, updateAdPosition)

function updateAdPosition() {
	if (adsWrapper.value) {
		init_ads_window()
		initDevicePixelRatioWatcher()
	}
}
</script>

<template>
	<a
		ref="upgradeLink"
		href="https://modrinth.plus?app"
		class="absolute bottom-[calc(var(--right-bar-width)*5/6)] w-full flex justify-center items-center gap-1 px-4 py-3 text-purple font-medium hover:underline z-10"
		target="_blank"
	>
		<ArrowBigUpDashIcon class="text-2xl" />
		{{ formatMessage(messages.upgradeToModrinthPlus) }}
	</a>
	<div ref="adsWrapper" class="ad-parent relative flex w-full justify-center bg-surface-1">
		<div class="aspect-[6/5] w-[--right-bar-width] shrink-0" aria-hidden="true" />
	</div>
</template>
