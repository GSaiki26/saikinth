<script setup lang="ts">
import HostingServersPage from '@/platform/adapters/hosting/servers-page.vue'

import LocalServersSection from '../local-servers-section.vue'
</script>

<template>
	<div class="flex flex-col">
		<LocalServersSection />
		<HostingServersPage />
	</div>
</template>
