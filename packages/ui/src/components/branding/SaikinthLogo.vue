<script setup lang="ts">
import { SaikinthLogoImage } from '@modrinth/assets'
</script>

<template>
	<span
		class="inline-flex aspect-square shrink-0 items-center justify-center overflow-hidden rounded-[22%] bg-white p-[6%]"
	>
		<img
			:src="SaikinthLogoImage"
			alt=""
			draggable="false"
			class="pointer-events-none size-full object-contain"
		/>
	</span>
</template>
