<template>
	<div class="page">
		<h1 class="m-0 text-3xl font-semibold">Changelog</h1>
		<p class="my-3">Keep up-to-date on what's new with Modrinth.</p>
		<NuxtPage />
	</div>
</template>

<script lang="ts" setup>
useSeoMeta({
	title: 'Modrinth Changelog',
	ogTitle: 'Modrinth Changelog',
	description: "Keep up-to-date on what's new with Modrinth.",
	ogDescription: "Keep up-to-date on what's new with Modrinth.",
	ogType: 'website',
	twitterCard: 'summary',
})
</script>

<style scoped>
.page {
	padding: 1rem;
	margin-left: auto;
	margin-right: auto;
	max-width: 56rem;
}
</style>
