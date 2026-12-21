---
layout: home

hero:
  name: Nostube Desktop
  text: Nostr video, native on your desktop
  tagline: A fast desktop client for Nostr videos, Shorts and live streams, built with Rust, GPUI and libmpv. It keeps a local relay and media cache, so it starts instantly and keeps working offline.
  image:
    src: /logo.png
    alt: Nostube Desktop
  actions:
    - theme: brand
      text: Install
      link: /guide/installation
    - theme: alt
      text: What is Nostube Desktop?
      link: /guide/
    - theme: alt
      text: Where data is stored
      link: /guide/data-locations

features:
  - icon: 🎬
    title: Native playback
    details: Videos play through libmpv with hardware decoding, subtitles, chapters and speed control.
    link: /guide/
  - icon: 📱
    title: Shorts and live
    details: A looping vertical Shorts player, and live streams with chat.
    link: /guide/
  - icon: 💾
    title: Local relay and cache
    details: An embedded SQLite relay with offline search, and a cache for videos and thumbnails on your disk.
    link: /guide/data-locations
  - icon: 🔐
    title: Remote signing
    details: Sign in with Nostr Connect (NIP-46). Your private key stays in your signer app.
    link: /guide/data-locations#login-credentials
---
