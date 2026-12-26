//! Zapping from the app: the button, its state per target and the payment steps.
//! The dialog is in `zap_dialog.rs`, everything without UI in [`crate::zaps`].

use crate::app::zap_feedback::{pulsing, shown_total};
use crate::text_edit::TextEditBuffer;
use crate::zaps::flow::{self, Order, Prepared};
use crate::zaps::nwc::{ConnectError, PayOutcome, Wallet, WalletLine};
use crate::zaps::{ClickAction, ZapError, ZapPhase, ZapTarget, click_action};
use crate::*;

const LONG_PRESS: Duration = Duration::from_millis(500);
/// Same amber as the zap badges.
const ZAP_COLOR: u32 = 0xfbbf24;

pub(crate) struct Payment {
    pub(crate) sats: u64,
    pub(crate) phase: ZapPhase,
    /// Answers for an older attempt are ignored.
    pub(crate) attempt: u64,
    pub(crate) comment: String,
    /// The connected wallet pays, not someone who scans a code.
    pub(crate) by_wallet: bool,
    pub(crate) started_at: u64,
    pub(crate) confirmed_at: Option<Instant>,
    pub(crate) prepared: Option<Prepared>,
    pub(crate) qr: Option<Arc<RenderImage>>,
}

impl Payment {
    pub(crate) fn new(sats: u64, comment: String, attempt: u64) -> Self {
        Self {
            sats,
            phase: ZapPhase::Preparing,
            attempt,
            comment,
            by_wallet: false,
            started_at: crate::community_ui::now_unix_secs(),
            confirmed_at: None,
            prepared: None,
            qr: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZapField {
    Amount,
    Comment,
}

pub(crate) struct ZapDialog {
    pub(crate) target: ZapTarget,
    pub(crate) field: ZapField,
    pub(crate) amount: TextEditBuffer,
    pub(crate) comment: TextEditBuffer,
    pub(crate) save_default: bool,
    pub(crate) error: Option<String>,
}

#[derive(Default)]
pub(crate) struct ZapState {
    pub(crate) wallet: Option<Wallet>,
    pub(crate) wallet_connecting: bool,
    pub(crate) payments: HashMap<String, Payment>,
    /// Sats per target, from receipts (not checked with the provider) and own confirmed zaps.
    totals: HashMap<String, u64>,
    pub(crate) dialog: Option<ZapDialog>,
    attempts: u64,
    /// The mouse button is down since press number `presses`.
    pressed: bool,
    presses: u64,
    /// The dialog opened while the button was held: releasing it must not zap.
    long_press_done: bool,
}

/// Where a zap button sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZapButtonStyle {
    /// Icon above the amount, beside a Short.
    Vertical,
    /// Icon and amount in a row.
    Row,
}

impl ZapDialog {
    fn new(target: ZapTarget, sats: u64) -> Self {
        let mut amount = TextEditBuffer::new();
        amount.set_text(&sats.to_string());
        amount.select_all();
        Self {
            target,
            field: ZapField::Amount,
            amount,
            comment: TextEditBuffer::new(),
            save_default: false,
            error: None,
        }
    }
}

pub(crate) fn video_zap_target(video: &VideoItem) -> Option<ZapTarget> {
    let video_ref = video.video_ref();
    (is_hex_event_id(&video.id) && is_hex_event_id(&video.pubkey)).then(|| ZapTarget {
        recipient: video.pubkey.to_ascii_lowercase(),
        event_id: video.id.clone(),
        address: video_ref.address(),
        kind: video.kind,
        relays: Vec::new(),
    })
}

/// The host gets the money: streams are often published by the streaming service.
pub(crate) fn live_zap_target(stream: &live::model::LiveStream) -> Option<ZapTarget> {
    (is_hex_event_id(&stream.event_id) && is_hex_event_id(&stream.host_pubkey)).then(|| ZapTarget {
        recipient: stream.host_pubkey.to_ascii_lowercase(),
        event_id: stream.event_id.clone(),
        address: Some(stream.address.clone()),
        kind: 30311,
        relays: stream.relays.clone(),
    })
}

pub(crate) fn zap_error_text(lang: Language, error: &ZapError) -> String {
    let sats = crate::components::format_sats_amount;
    match error {
        ZapError::ProfileUnavailable => tr(lang, "zap.err.profile").into(),
        ZapError::NoLightningAddress => tr(lang, "zap.err.no_address").into(),
        ZapError::Provider(detail) => tf(lang, "zap.err.provider", &[detail]),
        ZapError::AmountOutOfRange { min, max } => {
            tf(lang, "zap.err.range", &[&sats(*min), &sats(*max)])
        }
        ZapError::InvoiceMismatch => tr(lang, "zap.err.invoice").into(),
        ZapError::NotSigned => tr(lang, "zap.err.not_signed").into(),
        ZapError::AccountChanged => tr(lang, "zap.err.account").into(),
        ZapError::WalletUnreachable => tr(lang, "zap.err.unreachable").into(),
        ZapError::Wallet(detail) => tf(lang, "zap.err.wallet", &[detail]),
    }
}

impl NosTubeApp {
    fn zap_relays_for(&self, target: &ZapTarget) -> Vec<String> {
        let recipient = self.cached_author_relays(&target.recipient);
        crate::community::outbox::zap_request_relays(
            &target.relays,
            recipient.as_ref(),
            None,
            &self.settings.active_relays(),
            &self.session_state.own_outbox_relays(),
            &self.default_zap_relays(),
        )
    }

    fn known_lightning_address(&self, pubkey: &str) -> Option<String> {
        self.profiles.lightning_address(pubkey)
    }

    fn is_own_zap_target(&self, target: &ZapTarget) -> bool {
        self.session_state.scope.matches_pubkey(&target.recipient)
    }

    /// Loads how much was zapped, for the number on the button.
    pub(crate) fn load_zap_total(&mut self, target: Option<ZapTarget>, cx: &mut Context<Self>) {
        let Some(target) = target else {
            return;
        };
        let key = target.key();
        let relays = self.zap_relays_for(&target);
        self.resolve_author_relays(vec![target.recipient.clone()], cx);
        self.spawn_tokio_update(
            flow::fetch_total(target, relays),
            move |this, total, _| {
                // A zap confirmed just now may not have its receipt yet.
                let known = this.zaps.totals.entry(key).or_default();
                *known = (*known).max(total);
            },
            cx,
        );
    }

    pub(crate) fn open_zap_dialog(&mut self, target: ZapTarget, cx: &mut Context<Self>) {
        if self.is_own_zap_target(&target) {
            return;
        }
        let key = target.key();
        let finished = |payment: &Payment| click_action(Some(&payment.phase)) == ClickAction::Zap;
        let mut dialog = ZapDialog::new(target, self.settings.default_zap_sats);
        if self.zaps.payments.get(&key).is_some_and(finished)
            && let Some(payment) = self.zaps.payments.remove(&key)
            && matches!(payment.phase, ZapPhase::Failed(_))
        {
            // Another try starts with what the user had typed.
            dialog.amount.set_text(&payment.sats.to_string());
            dialog.amount.select_all();
            dialog.comment.set_text(&payment.comment);
        }
        self.search_focused = false;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.zaps.dialog = Some(dialog);
        cx.notify();
    }

    pub(crate) fn close_zap_dialog(&mut self, cx: &mut Context<Self>) {
        self.zaps.dialog = None;
        cx.notify();
    }

    /// Forgets an attempt that has not moved money, or that the user decided to repeat.
    pub(crate) fn discard_zap(&mut self, key: &str, cx: &mut Context<Self>) {
        let paying = |payment: &Payment| payment.phase == ZapPhase::Paying;
        if !self.zaps.payments.get(key).is_some_and(paying) {
            self.zaps.payments.remove(key);
        }
        cx.notify();
    }

    fn click_zap(&mut self, target: ZapTarget, cx: &mut Context<Self>) {
        self.zaps.pressed = false;
        if std::mem::take(&mut self.zaps.long_press_done) || self.is_own_zap_target(&target) {
            return;
        }
        let phase = self.zaps.payments.get(&target.key()).map(|p| &p.phase);
        match click_action(phase) {
            ClickAction::Ignore if self.zaps.wallet.is_some() => {}
            ClickAction::Ignore | ClickAction::ShowDialog => self.open_zap_dialog(target, cx),
            ClickAction::Zap => {
                let sats = self.settings.default_zap_sats;
                if self.zaps.wallet.is_none() {
                    // The invoice will be shown there.
                    self.open_zap_dialog(target.clone(), cx);
                }
                self.start_zap(target, sats, String::new(), cx);
            }
        }
    }

    fn press_zap(&mut self, target: ZapTarget, cx: &mut Context<Self>) {
        self.zaps.pressed = true;
        self.zaps.long_press_done = false;
        self.zaps.presses += 1;
        let press = self.zaps.presses;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LONG_PRESS).await;
            let _ = this.update(cx, |this, cx| {
                if this.zaps.pressed && this.zaps.presses == press {
                    this.zaps.pressed = false;
                    this.zaps.long_press_done = true;
                    this.open_zap_dialog(target, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_zap(
        &mut self,
        target: ZapTarget,
        sats: u64,
        comment: String,
        cx: &mut Context<Self>,
    ) {
        let key = target.key();
        let phase = self.zaps.payments.get(&key).map(|p| &p.phase);
        if self.is_own_zap_target(&target) || click_action(phase) != ClickAction::Zap {
            return;
        }
        self.zaps.attempts += 1;
        let attempt = self.zaps.attempts;
        let wallet = self.zaps.wallet.clone();
        let payment = Payment {
            by_wallet: wallet.is_some(),
            ..Payment::new(sats, comment.clone(), attempt)
        };
        self.zaps.payments.insert(key.clone(), payment);
        // Connects while the invoice is made, so that the wallet can be asked at once.
        let line = wallet.map(|wallet| self.runtime.spawn(async move { wallet.open_line().await }));
        self.hint_at_signer(key.clone(), attempt, cx);

        let ticket = self.session_state.current_ticket();
        let is_current_video = self
            .selected_video
            .as_ref()
            .is_some_and(|video| video.id == target.event_id);
        let order = Order {
            sats,
            comment,
            timestamp_secs: (is_current_video && self.playback.position >= 1.0)
                .then_some(self.playback.position as u64),
            relays: self.zap_relays_for(&target),
            known_address: self.known_lightning_address(&target.recipient),
            signer: self
                .account_session
                .clone()
                .map(|session| (session, ticket.generation)),
            target: target.clone(),
        };
        self.spawn_tokio_update(
            flow::prepare(order),
            move |this, result, cx| {
                // Cancelled or replaced in the meantime.
                if this.zap_payment(&key, attempt).is_none() {
                    return;
                }
                match result {
                    _ if !this.session_state.is_current(&ticket) => {
                        this.fail_zap(&key, attempt, ZapError::AccountChanged, cx);
                    }
                    Err(error) => this.fail_zap(&key, attempt, error, cx),
                    Ok(prepared) => this.pay_zap(target, attempt, prepared, line, cx),
                }
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn zap_payment(&mut self, key: &str, attempt: u64) -> Option<&mut Payment> {
        let payment = self.zaps.payments.get_mut(key)?;
        (payment.attempt == attempt).then_some(payment)
    }

    pub(crate) fn zap_dialog_shows(&self, key: &str) -> bool {
        let dialog = self.zaps.dialog.as_ref();
        dialog.is_some_and(|dialog| dialog.target.key() == key)
    }

    fn fail_zap(&mut self, key: &str, attempt: u64, error: ZapError, cx: &mut Context<Self>) {
        let text = zap_error_text(self.settings.language, &error);
        if let Some(payment) = self.zap_payment(key, attempt) {
            payment.phase = ZapPhase::Failed(error);
        }
        // The dialog shows the error itself.
        if !self.zap_dialog_shows(key) {
            self.show_zap_problem(text, cx);
        }
    }

    fn pay_zap(
        &mut self,
        target: ZapTarget,
        attempt: u64,
        prepared: Prepared,
        line: Option<tokio::task::JoinHandle<Option<WalletLine>>>,
        cx: &mut Context<Self>,
    ) {
        let key = target.key();
        let wallet = self.zaps.wallet.clone();
        let Some(payment) = self.zap_payment(&key, attempt) else {
            return;
        };
        payment.prepared = Some(prepared.clone());
        let Some(wallet) = wallet else {
            // Capitals make a QR code with fewer dots.
            let text = format!("lightning:{}", prepared.invoice.bolt11).to_ascii_uppercase();
            payment.qr = nip46::qr_bgra(&text, 280)
                .ok()
                .and_then(|(width, height, pixels)| bgra_to_render_image(width, height, pixels));
            payment.phase = ZapPhase::AwaitingPayment;
            payment.by_wallet = false;
            self.watch_zap(target, attempt, prepared, cx);
            return;
        };
        payment.phase = ZapPhase::Paying;
        let invoice = prepared.invoice.bolt11.clone();
        self.spawn_tokio_update(
            async move {
                let line = match line {
                    Some(line) => line.await.ok().flatten(),
                    None => None,
                };
                wallet.pay(&invoice, line).await
            },
            move |this, outcome, cx| match outcome {
                PayOutcome::Paid => this.confirm_zap(&key, attempt, cx),
                PayOutcome::Refused(detail) => {
                    this.fail_zap(&key, attempt, ZapError::Wallet(detail), cx);
                }
                PayOutcome::NotSent => {
                    this.fail_zap(&key, attempt, ZapError::WalletUnreachable, cx);
                }
                PayOutcome::Unconfirmed => {
                    if let Some(payment) = this.zap_payment(&key, attempt) {
                        payment.phase = ZapPhase::Unconfirmed;
                    }
                    if !this.zap_dialog_shows(&key) {
                        this.show_zap_problem(
                            tr(this.settings.language, "zap.unconfirmed_short"),
                            cx,
                        );
                    }
                    this.watch_zap(target, attempt, prepared, cx);
                }
            },
            cx,
        );
        cx.notify();
    }

    fn watch_zap(
        &mut self,
        target: ZapTarget,
        attempt: u64,
        prepared: Prepared,
        cx: &mut Context<Self>,
    ) {
        let key = target.key();
        self.spawn_tokio_update(
            flow::wait_until_paid(target, prepared),
            move |this, paid, cx| {
                if paid {
                    this.confirm_zap(&key, attempt, cx);
                } else if this
                    .zap_payment(&key, attempt)
                    .is_some_and(|payment| payment.phase == ZapPhase::AwaitingPayment)
                {
                    // The invoice is about to expire. The next click makes a new one.
                    this.zaps.payments.remove(&key);
                }
            },
            cx,
        );
    }

    fn confirm_zap(&mut self, key: &str, attempt: u64, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let Some(payment) = self.zap_payment(key, attempt) else {
            return;
        };
        payment.phase = ZapPhase::Confirmed;
        payment.confirmed_at = Some(Instant::now());
        payment.qr = None;
        let sats = payment.sats;
        // A zap by the wallet has counted since the click and must not vanish now.
        let counts = payment.by_wallet
            || payment
                .prepared
                .as_ref()
                .is_some_and(|prepared| prepared.receipt_pubkey.is_some());
        if counts {
            let total = self.zaps.totals.entry(key.to_string()).or_default();
            *total = total.saturating_add(sats);
        }
        if !self.zap_dialog_shows(key) {
            let sats = crate::components::format_sats_amount(sats);
            self.set_notice(tf(lang, "zap.sent", &[&sats]), cx);
        }
        self.schedule_zap_redraws(cx);
        cx.notify();
    }

    /// Reads the wallet of the account that just signed in.
    pub(crate) fn load_wallet(&mut self, pubkey: &str) {
        self.zaps.wallet = match keychain::load_wallet(pubkey) {
            Ok(json) => json.as_deref().and_then(Wallet::from_json),
            Err(err) => {
                eprintln!("[zaps] cannot read the wallet connection: {err}");
                None
            }
        };
    }

    /// Checks a connection string and keeps it for this account. `on_done` gets an error
    /// text or `None`.
    pub(crate) fn connect_wallet(
        &mut self,
        uri: String,
        on_done: impl FnOnce(Option<&'static str>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(pubkey) = self.session_state.scope.pubkey().map(str::to_string) else {
            return;
        };
        if std::mem::replace(&mut self.zaps.wallet_connecting, true) {
            return;
        }
        let ticket = self.session_state.current_ticket();
        self.spawn_tokio_update(
            async move { Wallet::connect(&uri).await },
            move |this, result, cx| {
                this.zaps.wallet_connecting = false;
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                let error = match result {
                    Ok(wallet) => {
                        let saved = wallet
                            .to_json()
                            .and_then(|json| keychain::save_wallet(&pubkey, &json));
                        this.zaps.wallet = Some(wallet);
                        saved.err().map(|_| "settings.wallet.err_save")
                    }
                    Err(ConnectError::InvalidUri) => Some("settings.wallet.err_uri"),
                    Err(ConnectError::Unreachable) => Some("settings.wallet.err_unreachable"),
                    Err(ConnectError::CannotPay) => Some("settings.wallet.err_cannot_pay"),
                };
                let lang = this.settings.language;
                on_done(error.map(|key| tr(lang, key)), cx);
            },
            cx,
        );
        cx.notify();
    }

    /// Forgets the wallet connection. `false` if the keychain refuses to delete it.
    pub(crate) fn disconnect_wallet(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(pubkey) = self.session_state.scope.pubkey()
            && let Err(err) = keychain::delete_wallet(pubkey)
        {
            let detail = truncate_chars(&err.to_string(), 36);
            let lang = self.settings.language;
            self.set_notice(tf(lang, "notice.keychain_delete_failed", &[&detail]), cx);
            return false;
        }
        self.zaps.wallet = None;
        cx.notify();
        true
    }

    /// The bolt with the zapped sats. Click: default amount; hold or right click: dialog.
    pub(crate) fn render_zap_button(
        &self,
        id: &'static str,
        target: ZapTarget,
        style: ZapButtonStyle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let key = target.key();
        let own = self.is_own_zap_target(&target);
        let payment = self.zaps.payments.get(&key);
        let phase = payment.map(|payment| &payment.phase);
        let on_its_way = payment.is_some_and(Payment::is_on_its_way);
        let paid = payment.is_some_and(Payment::shows_check_mark);
        let busy = !on_its_way
            && matches!(
                phase,
                Some(ZapPhase::Preparing | ZapPhase::Paying | ZapPhase::AwaitingPayment)
            );
        let total = shown_total(self.zaps.totals.get(&key).copied().unwrap_or(0), payment);
        let vertical = style == ZapButtonStyle::Vertical;
        let lit = total > 0 || busy;
        let label = if busy {
            "…".to_string()
        } else if phase == Some(&ZapPhase::Unconfirmed) {
            "?".to_string()
        } else {
            compact_sats(total)
        };
        let sats = crate::components::format_sats_amount(self.settings.default_zap_sats);
        let tip: SharedString = if own {
            tr(lang, "zap.own_tip").into()
        } else if on_its_way {
            tr(lang, "zap.sending").into()
        } else {
            tf(lang, "zap.tip", &[&sats]).into()
        };

        let icon = icons::icon(
            if paid {
                icons::Icon::Check
            } else {
                icons::Icon::Zap
            },
            if vertical { 16.0 } else { 14.0 },
        );

        div()
            .id(id)
            .flex()
            .when(vertical, |el| el.flex_col())
            .when(!vertical, |el| el.flex_row().gap_1())
            .items_center()
            .justify_center()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(if lit {
                rgba((ZAP_COLOR << 8) | 0x22)
            } else {
                rgb(BG_BUTTON)
            })
            .border_1()
            .border_color(if lit {
                rgba((ZAP_COLOR << 8) | 0x88)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .text_xs()
            .text_color(rgb(if lit { ZAP_COLOR } else { TEXT_PRIMARY }))
            .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
            .when(!own, |el| {
                let (pressed, for_dialog) = (target.clone(), target.clone());
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.press_zap(pressed.clone(), cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.zaps.pressed = false),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.open_zap_dialog(for_dialog.clone(), cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.click_zap(target.clone(), cx);
                    }))
            })
            .child(if on_its_way {
                pulsing("zap-on-its-way", div().child(icon))
            } else {
                icon.into_any_element()
            })
            .child(div().text_xs().child(label))
            .into_any_element()
    }
}

/// Short enough for a button: `950`, `1.2k`, `21k`, `3.4M`.
fn compact_sats(sats: u64) -> String {
    let scaled = |unit: u64, suffix: &str| {
        let tenths = sats / (unit / 10);
        if tenths < 100 && !tenths.is_multiple_of(10) {
            format!("{}.{}{suffix}", tenths / 10, tenths % 10)
        } else {
            format!("{}{suffix}", tenths / 10)
        }
    };
    match sats {
        0..1_000 => sats.to_string(),
        1_000..1_000_000 => scaled(1_000, "k"),
        _ => scaled(1_000_000, "M"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_fit_on_a_button() {
        for (sats, text) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1k"),
            (1_250, "1.2k"),
            (21_900, "21k"),
            (999_999, "999k"),
            (3_400_000, "3.4M"),
        ] {
            assert_eq!(compact_sats(sats), text);
        }
    }

    #[test]
    fn a_stream_pays_its_host() {
        let (host, publisher) = ("aa".repeat(32), "bb".repeat(32));
        let mut stream = live::model::LiveStream {
            address: format!("30311:{publisher}:show"),
            event_id: "cc".repeat(32),
            publisher_pubkey: publisher,
            host_pubkey: host.clone(),
            identifier: "show".into(),
            title: String::new(),
            summary: String::new(),
            image_url: None,
            streaming_url: None,
            recording_url: None,
            status: live::model::LiveStreamStatus::Live,
            raw_status: "live".into(),
            starts_at: None,
            ends_at: None,
            updated_at: 0,
            relays: vec!["wss://stream.example".into()],
            tags: vec![],
            content_warning: None,
            viewers: None,
        };
        let target = live_zap_target(&stream).unwrap();
        assert_eq!(target.recipient, host);
        assert_eq!(target.key(), stream.address);
        assert_eq!(target.relays, stream.relays);
        stream.host_pubkey = "direct-url".into();
        assert_eq!(live_zap_target(&stream), None);
    }
}
