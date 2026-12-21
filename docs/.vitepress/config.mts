import { defineConfig } from 'vitepress'

export default defineConfig({
  title: 'Nostube Desktop',
  // Served from https://flox1an.github.io/nostube-desktop/ (GitHub Pages project site).
  base: '/nostube-desktop/',
  description: 'The native desktop video client for Nostr',
  cleanUrls: true,
  lastUpdated: true,
  themeConfig: {
    logo: '/logo.png',
    nav: [
      { text: 'Guide', link: '/guide/' },
      { text: 'Installation', link: '/guide/installation' },
      { text: 'Nostube docs', link: 'https://flox1an.github.io/nostube/' },
      { text: 'nostu.be', link: 'https://nostu.be' },
    ],
    sidebar: [
      {
        text: 'Guide',
        items: [
          { text: 'What is Nostube Desktop?', link: '/guide/' },
          { text: 'Installation', link: '/guide/installation' },
          { text: 'Where data is stored', link: '/guide/data-locations' },
        ],
      },
    ],
    socialLinks: [{ icon: 'github', link: 'https://github.com/flox1an/nostube-desktop' }],
    editLink: { pattern: 'https://github.com/flox1an/nostube-desktop/edit/main/docs/:path' },
    search: { provider: 'local' },
    footer: { message: 'Released under the MIT License.' },
  },
})
