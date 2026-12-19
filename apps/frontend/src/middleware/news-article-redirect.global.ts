import { articles } from '@modrinth/blog'

const ARTICLE_PATH = /^\/news\/article\/([\w-]+)\/?$/

/**
 * Article sources are not shipped with the fork, so links to an article that is
 * not bundled are sent to the upstream article on modrinth.com.
 */
export default defineNuxtRouteMiddleware((to) => {
	const slug = ARTICLE_PATH.exec(to.path)?.[1]
	if (!slug || articles.some((article) => article.slug === slug)) return

	return navigateTo(`https://modrinth.com/news/article/${slug}/`, {
		external: true,
		redirectCode: 302,
	})
})
