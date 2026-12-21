# Where data is stored

Nostube Desktop keeps its data in three places:

- a **data folder** with settings, watch history and the local relay database,
- a **cache folder** with downloaded videos and thumbnails,
- the operating system's **credential store** for your login.

The app creates the folders on first start. **Settings → Playback** shows the path of the settings file.

## What is in the folders

| File or folder         | Contents                                                                                                       |
| ---------------------- | -------------------------------------------------------------------------------------------------------------- |
| `settings.json`        | Your settings: relays, Blossom servers, language, filters, cache size, playback                                |
| `history.json`         | Watch history and the resume positions for Continue Watching                                                    |
| `community_state.json` | Mutes you set without being signed in, trust filter settings, which notifications you have read                 |
| `events.sqlite3`       | The local Nostr relay: the video, profile, comment and list events the app has seen, with the full-text search index. SQLite also keeps `events.sqlite3-wal` and `events.sqlite3-shm` next to it while the app runs |
| `blossom/`             | Cached videos and thumbnails from Blossom servers, stored under their SHA-256 hash                               |
| `external/`            | Cached videos and thumbnails from all other hosts                                                                |

The first four live in the data folder, `blossom/` and `external/` in the cache folder.

## macOS

| What        | Location                                                 |
| ----------- | -------------------------------------------------------- |
| Data folder | `~/Library/Application Support/nostube-native/`          |
| Cache       | `~/Library/Caches/nostube-native/`                       |
| Login       | Keychain, service `be.nostu.native`, account `nip46-session` |

## Linux

| What        | Location                                                              |
| ----------- | --------------------------------------------------------------------- |
| Data folder | `~/.config/nostube-native/`                                           |
| Cache       | `~/.cache/nostube-native/`                                            |
| Login       | Secret Service (GNOME Keyring, KWallet), service `be.nostu.native`, account `nip46-session` |

The paths are always below your home folder. The app does not read `XDG_CONFIG_HOME` or `XDG_CACHE_HOME` yet.

## Windows

::: warning The app does not use the Windows app folders yet
The app builds its paths from the `HOME` environment variable, which Windows does not set by default. Until this is fixed, where the files end up depends on how you start the app. Windows is [not tested yet](./installation#windows).
:::

If `HOME` is set, for example in Git Bash:

| What        | Location                                 |
| ----------- | ---------------------------------------- |
| Data folder | `%HOME%\.config\nostube-native\`         |
| Cache       | `%HOME%\.cache\nostube-native\`          |

If `HOME` is not set, the files land in the folder the app was started from (the working directory):

| File                                              | Location in the working directory              |
| ------------------------------------------------- | ---------------------------------------------- |
| Settings                                          | `.nostube-native-settings.json`                |
| Watch history                                     | `history.json`                                 |
| `community_state.json`, `events.sqlite3`          | `.config\nostube-native\`                      |
| Cache (`blossom\`, `external\`)                   | `.nostube-native-cache\`                       |

The login is stored in the Windows Credential Manager, service `be.nostu.native`, account `nip46-session`.

## Login credentials

You sign in with Nostr Connect (NIP-46): your private key (nsec) stays in your signer app and never reaches Nostube Desktop. The app stores only its own connection to the signer: a client key that it created for this connection, the signer's public key, your public key, the relays used to reach the signer and the permissions you granted.

This connection is kept **only in the credential store**, never in the data or cache folder. Deleting those folders therefore does **not** sign you out.

To remove the login:

- sign out in the app, which deletes the entry, or
- delete the entry with the name `be.nostu.native` in the credential store yourself. On macOS:

  ```bash
  security delete-generic-password -s be.nostu.native -a nip46-session
  ```

  You can also search for `be.nostu.native` in the Keychain Access app.

## Cache size

Settings → Cache sets the maximum size of the cache, 2 GB by default. When the cache grows past the limit, the files used least recently are deleted first. You can turn caching off separately for videos and for thumbnails, and empty the cache there.

## Backing up, moving and resetting

- **Back up or move to another computer:** copy the data folder. The cache can be rebuilt and does not need to be copied. Sign in again on the new computer, because the login stays in the old computer's credential store.
- **Reset the app:** quit it, then delete the data folder and the cache folder. To sign out as well, remove the login as described above.
- **Free disk space:** delete the cache folder, or empty the cache in the settings. Nothing in it is lost for good; the app downloads what it needs again.
