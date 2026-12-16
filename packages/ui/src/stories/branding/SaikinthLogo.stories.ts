import type { Meta, StoryObj } from '@storybook/vue3-vite'

import SaikinthLogo from '../../components/branding/SaikinthLogo.vue'
import SaikinthTextLogo from '../../components/branding/SaikinthTextLogo.vue'

const meta = {
	title: 'Branding/SaikinthLogo',
	component: SaikinthLogo,
} satisfies Meta<typeof SaikinthLogo>

export default meta
type Story = StoryObj<typeof meta>

export const Default: Story = {
	render: () => ({
		components: { SaikinthLogo },
		template: /*html*/ `<SaikinthLogo class="size-24" />`,
	}),
}

export const TextLogo: Story = {
	render: () => ({
		components: { SaikinthTextLogo },
		template: /*html*/ `<SaikinthTextLogo class="h-8 text-2xl text-contrast" />`,
	}),
}
