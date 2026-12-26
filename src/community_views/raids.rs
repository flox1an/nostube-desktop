use super::*;
use crate::community_ui::fetch_filters_once;
use crate::live::model::is_live_stream_allowed;
use nostr_sdk::prelude::Event;

impl NosTubeApp {
    pub(super) fn follow_raids(&mut self, sub_id: u64, events: &[Event], cx: &mut Context<Self>) {
        if self.community.live_chat.subscription_id != sub_id
            || !self.is_live_mode()
            || self.main_view_mode != MainViewMode::Player
        {
            return;
        }
        let Some(source) = &self.community.active_live_stream else {
            return;
        };
        let now = now_unix_secs();
        let Some(mut raid) = events
            .iter()
            .filter_map(|event| self.community.raids.accept(source, event, now))
            .last()
        else {
            return;
        };
        let mut relays = self.live_chat_relays();
        if let Some(hint) = raid.relay.take()
            && !relays.contains(&hint)
        {
            relays.push(hint);
        }
        let filter = raid.filter.clone();
        let task = self.runtime.spawn(async move {
            let mut events = fetch_filters_once(&relays, vec![filter.clone()], 4)
                .await
                .unwrap_or_default();
            events.extend(crate::local_relay::cached(filter).await);
            raid.resolve(&events, now_unix_secs())
                .map(|target| (raid, target))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some((raid, target))) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let state = &this.community;
                if state.live_chat.subscription_id == sub_id
                    && this.is_live_mode()
                    && this.main_view_mode == MainViewMode::Player
                    && state
                        .active_live_stream
                        .as_ref()
                        .is_some_and(|s| state.raids.still_current(&raid, s, now_unix_secs()))
                    && is_live_stream_allowed(
                        &target,
                        &state.moderation_policy,
                        &state.mutes,
                        ModerationSurface::Feed,
                    )
                {
                    this.open_live_stream(target, cx);
                }
            });
        })
        .detach();
    }
}
