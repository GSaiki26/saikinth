/**
 * A compiled blog article, as exported from `compiled/index.ts`.
 */
export interface BlogArticle {
	html: () => Promise<string>
	title: string
	summary: string
	date: string
	slug: string
	authors: string[]
	unlisted: boolean
	thumbnail: boolean
	short_title?: string
	short_summary?: string
}
