import { type MaybeRefOrGetter, toValue } from 'vue'

import { type FaviconVariant, getFaviconHeadLinks } from '~/utils/favicon.ts'

export function useFavicon(variant: MaybeRefOrGetter<FaviconVariant> = 'default') {
	useHead({
		link: () => getFaviconHeadLinks(toValue(variant)),
	})
}
