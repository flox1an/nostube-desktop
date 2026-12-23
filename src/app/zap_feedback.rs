//! What a zap looks like between the click and the answer of the wallet: it counts at once,
//! pulses while it is on its way, and shows a check mark when it is really paid.

use crate::app::zaps::Payment;
use crate::live::chat::LiveChatMessage;
use crate::zaps::ZapPhase;
use crate::*;
use gpui::{Animation, AnimationExt, pulsating_between};

const CHECK_MARK_FOR: Duration = Duration::from_secs(3);
/// How long the chat waits for the public receipt of a paid zap.
const RECEIPT_WAIT: Duration = Duration::from_secs(60);
/// After this time the signer app is probably waiting for the user.
const SIGNER_HINT_AFTER: Duration = Duration::from_secs(5);

impl Payment {
    /// The wallet will pay without any further step in this app. An invoice that is shown as
    /// a QR code is not on its way: nobody may ever scan it.
    pub(crate) fn is_on_its_way(&self) -> bool {
        self.by_wallet && matches!(self.phase, ZapPhase::Preparing | ZapPhase::Paying)
    }

    fn paid_within(&self, time: Duration) -> bool {
        self.phase == ZapPhase::Confirmed && self.confirmed_at.is_some_and(|at| at.elapsed() < time)
    }

    pub(crate) fn shows_check_mark(&self) -> bool {
        self.paid_within(CHECK_MARK_FOR)
    }

    /// Whether the chat shows this zap although its receipt is not there yet.
    fn belongs_in_chat(&self, messages: &[LiveChatMessage]) -> bool {
        if !self.is_on_its_way() && !self.paid_within(RECEIPT_WAIT) {
            return false;
        }
        let Some(prepared) = &self.prepared else {
            return true;
        };
        let invoice = prepared.invoice.bolt11.to_ascii_lowercase();
        // Without a receipt nobody else will ever see it in the chat.
        prepared.receipt_pubkey.is_some()
            && !messages
                .iter()
                .any(|msg| msg.zap_invoice.as_deref() == Some(invoice.as_str()))
    }
}

/// The number on the button, including a zap that is on its way.
pub(crate) fn shown_total(total: u64, payment: Option<&Payment>) -> u64 {
    let on_its_way = payment.filter(|payment| payment.is_on_its_way());
    total.saturating_add(on_its_way.map_or(0, |payment| payment.sats))
}

pub(crate) fn pulsing(id: &'static str, el: gpui::Div) -> AnyElement {
    let pulse = Animation::new(Duration::from_millis(1_200))
        .repeat()
        .with_easing(pulsating_between(0.35, 1.0))
        .with_max_fps(20.0);
    el.with_animation(id, pulse, |el, opacity| el.opacity(opacity))
        .into_any_element()
}

impl NosTubeApp {
    /// Draws again when the check mark and the row in the chat have had their time.
    pub(crate) fn schedule_zap_redraws(&self, cx: &mut Context<Self>) {
        for time in [CHECK_MARK_FOR, RECEIPT_WAIT] {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(time).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// The zap already looked sent. The bar with the notice may be hidden during playback.
    pub(crate) fn show_zap_problem(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.note_user_activity();
        self.set_notice(text, cx);
    }

    pub(crate) fn hint_at_signer(&self, key: String, attempt: u64, cx: &mut Context<Self>) {
        if self.account_session.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIGNER_HINT_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                let waiting = this
                    .zap_payment(&key, attempt)
                    .is_some_and(|payment| payment.phase == ZapPhase::Preparing);
                if waiting && !this.zap_dialog_shows(&key) {
                    this.show_zap_problem(tr(this.settings.language, "zap.preparing_signer"), cx);
                }
            });
        })
        .detach();
    }

    /// The user's own zap for the open stream, until its receipt arrives.
    pub(crate) fn render_own_chat_zap(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = &self.community.live_chat;
        let payment = self.zaps.payments.get(&chat.stream_address)?;
        if !payment.belongs_in_chat(&chat.messages) {
            return None;
        }
        let message = LiveChatMessage {
            id: "own-zap".into(),
            pubkey: self.session_state.scope.pubkey()?.to_string(),
            content: payment.comment.clone(),
            created_at: payment.started_at,
            stream_address: chat.stream_address.clone(),
            zap_amount_sats: Some(payment.sats),
            zap_invoice: None,
        };
        let row = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .child(self.render_chat_zap(&message, payment.sats, cx));
        if !payment.is_on_its_way() {
            return Some(row.into_any_element());
        }
        let note = div()
            .px_3()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .child(tr(self.settings.language, "zap.sending"));
        Some(
            row.child(pulsing("own-zap-sending", note))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zaps::ZapError;
    use crate::zaps::flow::Prepared;

    fn payment(phase: ZapPhase, by_wallet: bool) -> Payment {
        Payment {
            confirmed_at: (phase == ZapPhase::Confirmed).then(Instant::now),
            phase,
            by_wallet,
            ..Payment::new(21, String::new(), 1)
        }
    }

    fn receipt(invoice: &str) -> LiveChatMessage {
        LiveChatMessage {
            id: "receipt".into(),
            pubkey: "aa".repeat(32),
            content: String::new(),
            created_at: 0,
            stream_address: String::new(),
            zap_amount_sats: Some(21),
            zap_invoice: Some(invoice.into()),
        }
    }

    #[test]
    fn a_zap_counts_from_the_click_until_it_fails() {
        for (phase, by_wallet, total) in [
            (ZapPhase::Preparing, true, 121),
            (ZapPhase::Paying, true, 121),
            // Already part of the total.
            (ZapPhase::Confirmed, true, 100),
            (ZapPhase::Failed(ZapError::NotSigned), true, 100),
            (ZapPhase::Unconfirmed, true, 100),
            (ZapPhase::Preparing, false, 100),
            (ZapPhase::AwaitingPayment, false, 100),
        ] {
            let payment = payment(phase.clone(), by_wallet);
            assert_eq!(shown_total(100, Some(&payment)), total, "{phase:?}");
        }
        assert_eq!(shown_total(100, None), 100);
    }

    #[test]
    fn the_check_mark_goes_away() {
        let mut paid = payment(ZapPhase::Confirmed, true);
        assert!(paid.shows_check_mark());
        paid.confirmed_at = Instant::now().checked_sub(CHECK_MARK_FOR);
        assert!(!paid.shows_check_mark());
        assert!(!payment(ZapPhase::Paying, true).shows_check_mark());
    }

    #[test]
    fn the_chat_shows_a_zap_once() {
        let mut own = payment(ZapPhase::Preparing, true);
        assert!(own.belongs_in_chat(&[receipt("lnbc1other")]));

        own.prepared = Some(Prepared::for_tests("LNBC210N1OWN", Some("cc")));
        for phase in [ZapPhase::Paying, ZapPhase::Confirmed] {
            own.phase = phase;
            own.confirmed_at = Some(Instant::now());
            assert!(own.belongs_in_chat(&[receipt("lnbc1other")]));
            assert!(!own.belongs_in_chat(&[receipt("lnbc210n1own")]));
        }
        own.confirmed_at = Instant::now().checked_sub(RECEIPT_WAIT);
        assert!(!own.belongs_in_chat(&[]));

        let mut private = payment(ZapPhase::Paying, true);
        private.prepared = Some(Prepared::for_tests("lnbc1", None));
        assert!(!private.belongs_in_chat(&[]));
        assert!(!payment(ZapPhase::AwaitingPayment, false).belongs_in_chat(&[]));
    }
}
