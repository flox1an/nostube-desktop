# NosTube Outgoing Delivery Box Specification

Cross-client architecture spec for NosTube apps (Desktop, Android, Web). Hand this document directly to an implementing agent to achieve identical outgoing event tracking, per-relay confirmation status, explicit retry behavior, and Activity/Delivery UI parity across clients.

---

## 1. Core Principles

- **In-memory delivery tracker (no silent background retry queue):** Outgoing signed actions live in memory for the current session. Retries are always explicitly triggered by the user.
- **Exact event reuse on retry:** Retrying a failed or partially delivered operation **never re-signs** and **never re-sends to already-confirmed relays**. It reuses the exact same signed `Event` (same event ID) and targets only unconfirmed relays.
- **Double-click protection:** While an operation key is in flight (signing or sending), duplicate submissions for the same key are ignored so the user signs only once.
- **Session isolation:** Every tracked operation stores `session_generation`. Account switches or logout invalidate and remove all stale entries and in-flight locks immediately.
- **Deferred completion callbacks (`Unfinished`):** If an initial send reaches **zero** relays, the post-publish UI update (clearing a draft, inserting the event into the local comment/chat view, refreshing subscriptions, etc.) is stored keyed by `(op_key, event_id)` and runs **exactly once** if a later manual retry reaches at least one relay.
- **Local cache ingest on success:** As soon as at least one target relay confirms the event, ingest the signed event into the local relay/store.
- **Auto-expire fully confirmed items:** Only operations confirmed by **all** target relays disappear automatically after **5 seconds**. `PartialFailure`, `Signing`, `Sending`, `Failed`, `Rejected`, `Timeout`, and `Cancelled` stay visible until retried or dismissed.

---

## 2. Data Model

Keep the tracker pure and UI-independent so every transition can be unit-tested without network or UI frameworks.

### 2.1 Per-Relay Delivery State (`RelayDeliveryState`)
- `Pending` — waiting for relay `OK` response.
- `Confirmed` — relay accepted the event (`OK true`).
- `Rejected { reason: String }` — relay explicitly rejected (`OK false`).
- `Timeout` — connect, send, or total timeout expired.
- `Failed { reason: String }` — transport, socket, or invalid-relay error.

Helpers:
- `isConfirmed()` → true only for `Confirmed`.
- `isPending()` → true only for `Pending`.

### 2.2 Overall Operation Phase (`OperationPhase`)
- `Signing` — waiting for local or remote signer (NIP-46 / NIP-55 / NIP-07).
- `Sending` — signed event attached; at least one target relay is still `Pending`.
- `Confirmed` — **all** target relays are `Confirmed`.
- `PartialFailure` — no relay is `Pending`; at least one is `Confirmed`, and at least one failed/timed out/was rejected.
- `Failed` — no relay is `Pending`, none confirmed, and outcomes are mixed or include `Failed` (or relay list is empty).
- `Rejected { reason: String }` — signer rejected/lacked permission, **or** every target relay returned `Rejected` (use first relay's reason).
- `Timeout` — signer timed out, **or** every target relay timed out.
- `Cancelled` — signer request was cancelled or account changed during signing.

### 2.3 Relay Entry (`RelayDeliveryStatus`)
| Field | Type | Description |
| :--- | :--- | :--- |
| `relayUrl` | `String` | Normalized target relay URL (deduplicated). |
| `state` | `RelayDeliveryState` | Current outcome for this relay. |
| `attempts` | `Int` | Starts at `1` on initial send; incremented only when this relay is retried. |

### 2.4 Operation Entry (`DeliveryOperation`)
| Field | Type | Description |
| :--- | :--- | :--- |
| `key` | `String` | Logical action key (used for in-flight dedup and UI labeling). |
| `action` | `CommunityAction` | Typed action (`FollowSet`, `RelayList`, `MuteList`, `Comment`, `Reaction`, `Report`, `LiveChat`, `LegacyReply`, `Playlist`, `Deletion`, etc.). |
| `eventId` | `String?` | Hex event ID once signed. |
| `signedEvent` | `Event?` | Exact signed event retained for explicit retry. |
| `phase` | `OperationPhase` | Computed lifecycle phase. |
| `relays` | `List<RelayDeliveryStatus>` | Deduplicated target relays and their states. |
| `sessionGeneration` | `Long` | Session generation captured when signing started. |
| `seq` | `Long` | Monotonic sequence number for newest-first sorting. |
| `confirmedAt` | `Instant?` | Timestamp when phase transitioned to `Confirmed`; `null` otherwise. |

Helpers on `DeliveryOperation`:
- `isConfirmed()` → `relays.any { it.state.isConfirmed() }` (at least one relay accepted it).
- `retryTargets()` → `relays.filter { !it.state.isConfirmed() }.map { it.relayUrl }`.
- `unresolvedCount()` → `relays.count { !it.state.isConfirmed() }`.

### 2.5 Tracker Container (`DeliveryTracker`)
Holds:
- `operations: Map<String, DeliveryOperation>`
- `inFlightKeys: Set<String>`
- `nextSeq: Long`

### 2.6 Deferred Completion Store (`Unfinished<F>`)
Holds `Map<String, Pair<eventId: String, callback: F>>`:
- `keep(key, eventId, finish)` — stores work after an initial send reached zero relays.
- `take(key, eventId)` — returns and removes `finish` **only if** stored `eventId` matches; guarantees single execution and ignores callbacks from superseded attempts.
- `forget(key)` — clears any prior deferred work when a new `beginSigning(key)` starts.

---

## 3. State Machine & Phase Computation

```text
beginSigning(key, action, gen)
  ├─ key already in inFlightKeys → return false (ignore duplicate click)
  └─ else insert op(phase=Signing, seq++), add key to inFlightKeys, forget(key), return true

Signing result:
  ├─ Failure (Rejected / Timeout / Cancelled / AccountChanged / PermissionMissing / VerificationFailed)
  │    → remove key from inFlightKeys
  │    → set phase (AccountChanged → Cancelled; PermissionMissing → Rejected("missing permission: ...");
  │                 VerificationFailed → Failed)
  └─ Signed(event)
       → attachSigned(key, event, deduplicatedRelayUrls)
          - if relayUrls is empty → return error
          - init each unique relay as Pending with attempts = 1
          - phase = Sending; ensure key is in inFlightKeys
       → broadcast in parallel to all target relays
       → for each (url, relayState):
            recordRelayResult(key, url, relayState)
              - recompute phase (table below)
              - confirmedAt = (phase == Confirmed) ? now : null
              - if no relay is Pending → remove key from inFlightKeys
       → after all results recorded:
            - if op.isConfirmed() (≥ 1 relay Confirmed) → run onConfirmed(event)
            - else → unfinished.keep(key, event.id, onConfirmed); run onFailed(null)

Explicit Retry: prepareRetry(key)
  ├─ missing op, unsigned, or retryTargets() is empty → return null
  └─ else:
       - leave Confirmed relays untouched (state stays Confirmed, attempts unchanged)
       - for every unconfirmed relay: state = Pending, attempts += 1
       - phase = Sending, add key to inFlightKeys
       - return (signedEvent, retryTargets)
  → re-send exact signedEvent ONLY to retryTargets
  → record results per relay
  → if op.eventId == sent.id && op.isConfirmed() → unfinished.take(key, sent.id)?.invoke(sent)
```

### Phase Computation Precedence (`computePhase`)
Evaluate in this exact order:
1. `relays.isEmpty()` → `Failed`
2. `confirmed == relays.size` → `Confirmed`
3. `pending > 0` → `Sending`
4. `confirmed > 0` → `PartialFailure`
5. All relays `Timeout` → `Timeout`
6. All relays `Rejected` → `Rejected { reason: first reason }`
7. Otherwise → `Failed`

### Cleanup & Lifecycle Methods
- `dismiss(key)` — removes `key` **only if** `!inFlightKeys.contains(key)` (refuses to dismiss active `Signing`/`Sending` operations).
- `dismissConfirmed()` — removes all operations not in `inFlightKeys` whose phase is `Confirmed`.
- `expireConfirmed(now)` — removes operations where `confirmedAt != null && (now - confirmedAt) >= 5s`. Returns `true` if any entry was removed (triggers UI update & closes popover if empty).
- `invalidateGeneration(currentGen)` — deletes all operations with `sessionGeneration != currentGen` and removes their keys from `inFlightKeys`.
- `allOperations()` — returns all operations sorted newest-first by `seq` descending.
- `summary()` — returns `(inFlight, problems, confirmed)`:
  - `inFlight`: `Signing`, `Sending`
  - `confirmed`: `Confirmed`
  - `problems`: `PartialFailure`, `Failed`, `Rejected`, `Timeout`, `Cancelled`
- `unconfirmedOperations()` — returns operations where `!op.isConfirmed()`.

---

## 4. Operation Key Naming

Keys define both deduplication scope and UI action labels:

| Key Pattern | Action Label | Notes |
| :--- | :--- | :--- |
| `follow:<owner_pubkey>` | Subscribe | Follow set (`kind 10020`) |
| `react:<canonical_video_key>` | Reaction | Like / dislike (`kind 7`) |
| `comment:<canonical_video_key>` | Comment | Video comment or reply (`kind 1111` / `1`) |
| `chat:<stream_address>` | Live chat | Live chat message (`kind 1311`) |
| `playlist:<identifier_or_key>` | Playlist | Playlist edit (`kind 30005`) |
| `report:<target_key>` | Report | Moderation report (`kind 1984`) |
| Anything else | Action | Fallback generic label |

---

## 5. Per-Relay Broadcast & Timeout Rules

Match the parallel send strategy used on Desktop (`publish_event_per_relay`):
- Filter targets to valid `ws://` / `wss://` relay URLs.
- Send to **all target relays in parallel** so total latency is bounded by the slowest relay, not the sum.
- **Fast path:** reuse an already-connected pooled socket first (`SEND_TIMEOUT = 5s`).
- **Fallback:** if no pooled socket exists, or send failed with a non-rejection error (`Timeout`, `State`, `Transport`), open a dedicated connection (`CONNECT_TIMEOUT = 5s`, `SEND_TIMEOUT = 5s`) and try once more.
  - Do **not** retry on explicit relay rejection (`OK false` / `ErrorKind::Rejected`) — a relay that answered "no" repeats itself.
- **Hard per-relay ceiling:** wrap the whole pooled-attempt + fallback-attempt in `TOTAL_SEND_TIMEOUT = 8s` → `RelayDeliveryState::Timeout` if exceeded.
- Return `List<Pair<relayUrl, RelayDeliveryState>>`.
- If at least one relay returned `Confirmed`, ingest the event into the local relay/store.

Target relay lists come from the **NIP-65 Outbox Router** (see `RELAY_OUTBOX_SPEC.md`):
- Comments (`1111`) → `commentPublishRelays`
- Reactions (`7`) → `reactionPublishRelays`
- Own content / follows / playlists / deletions (`34235`, `34236`, `5`, `10020`, `30005`) → `ownPublishRelays`
- NIP-65 relay list (`10002`) → `nip65PublishRelays`
- Private lists (`10000`) → `privateListRelays`

---

## 6. UI Specification

### 6.1 Top-Bar Activity Pill
- **Hidden** when `delivery.isEmpty()`.
- **Visual precedence** when visible (shows count of highest-priority bucket):
  1. `inFlight > 0` → accent dot + `inFlight` count.
  2. `problems > 0` → red dot + `problems` count.
  3. Otherwise → check icon + `confirmed` count (green).
- Clicking toggles the Activity popover. Auto-closes when the last item is dismissed, cleared, or expires.

### 6.2 Activity Popover
- Width ~340dp/px, max height ~420dp/px, scrollable body.
- **Header:** title (`Activity`), optional `Clear done` button (shown only when `confirmedCount > 0`), close `×` button.
- **Rows (newest-first by `seq`):**
  - Action label + phase badge colored by state:
    - `Signing` / `Sending`: accent
    - `Confirmed`: green
    - `PartialFailure`: amber
    - `Failed` / `Rejected` / `Timeout`: red
    - `Cancelled`: muted
  - Action buttons on row:
    - `Retry` — shown when `unresolvedCount > 0 && signedEvent != null && !inFlight`.
    - `×` Dismiss — shown when `!inFlight`.
  - Relay progress block (when `totalRelays > 0`):
    - Summary line: `"{done}/{total} relays confirmed"`.
    - One compact line per relay: status dot + stripped host (no `wss://`/`ws://` or trailing `/`) + right-aligned outcome (`…`, `OK`, `Timeout`, or truncated error/rejection reason ~28 chars).

### 6.3 Required Localization Keys
- `delivery.queue_title` ("Activity" / "Aktivitäten")
- `delivery.clear_done` ("Clear done" / "Erledigte löschen")
- `delivery.relays_confirmed` ("{}/{} relays confirmed" / "{}/{} Relays bestätigt")
- `delivery.signing`, `delivery.sending`, `delivery.confirmed`, `delivery.partial`, `delivery.failed`, `delivery.rejected`, `delivery.timeout`, `delivery.retry`
- `delivery.action.follow`, `delivery.action.reaction`, `delivery.action.comment`, `delivery.action.live_chat`, `delivery.action.playlist`, `delivery.action.report`, `delivery.action.other`

---

## 7. Known Gaps / Alignment Notes

To ensure full parity across clients, also route these actions through `DeliveryTracker` (currently bypassing it on Desktop):
- `submit_report` (`kind 1984`)
- `apply_contact_import` (`kind 10020`)
- `publish_nip65_relay_list` (`kind 10002`)
- `publish_mute_list_change` (`kind 10000`)

---

## 8. Verification Checklist & Required Unit Tests

- [ ] Three relays with 1 confirmed, 1 failed, 1 timeout → `isConfirmed == true`, `phase == PartialFailure`, `retryTargets` contains only the 2 unconfirmed relays.
- [ ] `prepareRetry` reuses exact signed event ID, leaves confirmed relay untouched (`attempts == 1`), sets unconfirmed relays back to `Pending` with `attempts == 2`.
- [ ] Duplicate `beginSigning` for the same in-flight key returns `false`.
- [ ] Signer failures (`Rejected`, `Timeout`, `Cancelled`, `PermissionMissing`, `AccountChanged`) set the right phase and release the in-flight lock so the user can retry.
- [ ] All-relays-failed operation stays in `unconfirmedOperations()` and remains recoverable via `prepareRetry`.
- [ ] `invalidateGeneration` deletes stale operations and unlocks stale keys while preserving current-generation entries.
- [ ] `allOperations` returns newest-first by `seq`.
- [ ] `dismiss` refuses `Signing`/`Sending` operations and removes finished ones; `dismissConfirmed` removes only fully `Confirmed` operations.
- [ ] `summary()` counts `(inFlight, problems, confirmed)` accurately across mixed states.
- [ ] `expireConfirmed(now)` auto-removes only fully `Confirmed` items after 5 seconds and leaves `PartialFailure`/open items alone.
- [ ] `Unfinished` runs at most once, matches exact `(key, eventId)`, and is cleared by `forget(key)`.
- [ ] Per-relay broadcast sends in parallel, skips dedicated retry on explicit `Rejected`, retries once on non-rejection failure, caps total per-relay wait at 8s, and ingests into local relay when ≥ 1 relay confirms.

---

## 9. Reference Implementation (Desktop)

- Pure tracker & `Unfinished`: `src/community/delivery.rs`
- Unit tests: `src/community/delivery_tests.rs`
- Parallel per-relay publisher: `src/community_ui.rs` (`publish_event_per_relay`)
- Dispatch & retry wiring: `src/community_views/actions.rs` (`dispatch_signed_action_to`, `retry_delivery_operation`)
- Top-bar pill badge: `src/app/top_bar.rs`
- Activity popover UI: `src/community_views/overlays.rs` (`render_delivery_queue_overlay`)
- Auto-expiry timer: `src/app/playback_controller.rs` (`expire_confirmed`)
- Companion routing spec: `RELAY_OUTBOX_SPEC.md` (Android repo)
