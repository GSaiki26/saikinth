<script setup lang="ts">
import { ServerStackIcon, SparklesIcon } from '@modrinth/assets'
import { computed } from 'vue'

import { useVIntl } from '../../composables/i18n'
import { commonMessages } from '../../utils/common-messages'

/**
 * Plain-text label for a Modrinth product (generic icon + product name), used where the
 * product's branded wordmark used to be.
 */
const props = defineProps<{
	product: 'hosting' | 'plus'
}>()

const { formatMessage } = useVIntl()

const icon = computed(() => (props.product === 'plus' ? SparklesIcon : ServerStackIcon))
const label = computed(() =>
	formatMessage(
		props.product === 'plus'
			? commonMessages.modrinthPlusLabel
			: commonMessages.modrinthHostingLabel,
	),
)
</script>

<template>
	<span class="inline-flex items-center gap-1.5 font-bold leading-none text-contrast">
		<component :is="icon" aria-hidden="true" class="size-[1em] shrink-0" />
		<span>{{ label }}</span>
	</span>
</template>
