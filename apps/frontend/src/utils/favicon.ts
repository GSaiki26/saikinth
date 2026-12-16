export type FaviconVariant = 'default' | 'review' | 'settings'

/** All variants currently share the Saikinth favicon; the map keeps per-variant icons possible. */
const FAVICON_HREFS: Record<FaviconVariant, string> = {
	default: '/favicon-32x32.png',
	settings: '/favicon-32x32.png',
	review: '/favicon-32x32.png',
}

export function getFaviconHeadLinks(variant: FaviconVariant = 'default') {
	const href = FAVICON_HREFS[variant]

	return [
		{
			rel: 'icon' as const,
			type: 'image/png',
			sizes: '32x32',
			href,
			key: 'favicon',
		},
		{
			rel: 'apple-touch-icon' as const,
			type: 'image/png',
			sizes: '32x32',
			href,
			key: 'apple-touch-icon',
		},
	]
}
