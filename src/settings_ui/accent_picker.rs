//! Appearance → accent colour: a swatch that opens a small floating colour picker with a
//! colour field, a hue bar, a hex input and a reset button.
//!
//! While dragging, the new colour already shows in every window; it is saved on release.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;

use crate::accent::{self, Hsv};
use crate::i18n::tr;
use crate::settings::AppSettings;
use crate::text_edit::TextEditBuffer;
use crate::ui_controls::*;

use super::SettingsWindow;

const PICKER_WIDTH: f32 = 208.0;
const FIELD_HEIGHT: f32 = 104.0;
const HUE_HEIGHT: f32 = 10.0;
const THUMB: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Saturation to the right, brightness upwards.
    Field,
    Hue,
}

type SharedBounds = Rc<Cell<Bounds<Pixels>>>;

pub(super) struct AccentPicker {
    pub(super) open: bool,
    pub(super) input: TextEditBuffer,
    /// Kept apart from the saved colour: greys have no hue of their own.
    hsv: Hsv,
    dragging: Option<Part>,
    swatch_bounds: SharedBounds,
    field_bounds: SharedBounds,
    hue_bounds: SharedBounds,
}

impl AccentPicker {
    pub(super) fn new(color: u32) -> Self {
        let mut input = TextEditBuffer::new();
        input.set_text(&accent::to_hex(color));
        Self {
            open: false,
            input,
            hsv: Hsv::from_rgb(color),
            dragging: None,
            swatch_bounds: SharedBounds::default(),
            field_bounds: SharedBounds::default(),
            hue_bounds: SharedBounds::default(),
        }
    }
}

/// Where the mouse is within `bounds`, from 0 to 1 on both axes.
fn fractions(position: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    let axis = |at: Pixels, start: Pixels, length: Pixels| {
        ((at - start).as_f32() / length.as_f32().max(1.0)).clamp(0.0, 1.0)
    };
    (
        axis(position.x, bounds.origin.x, bounds.size.width),
        axis(position.y, bounds.origin.y, bounds.size.height),
    )
}

fn moved(hsv: Hsv, part: Part, (x, y): (f32, f32)) -> Hsv {
    match part {
        Part::Field => Hsv {
            s: x,
            v: 1.0 - y,
            ..hsv
        },
        Part::Hue => Hsv { h: x, ..hsv },
    }
}

fn thumb(color: u32) -> Div {
    div()
        .absolute()
        .size(px(THUMB))
        .ml(px(-THUMB / 2.0))
        .rounded_full()
        .border_2()
        .border_color(rgb(0xffffff))
        .bg(rgb(color))
        .shadow_md()
}

fn measure(bounds: &SharedBounds) -> impl IntoElement + use<> {
    let bounds = bounds.clone();
    canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

fn start_drag(
    part: Part,
    cx: &mut Context<SettingsWindow>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
        this.input_active = false;
        this.input_error = None;
        this.accent_picker.dragging = Some(part);
        this.drag_accent(event.position, cx);
    })
}

impl SettingsWindow {
    /// Shows `color` in every window; `save` also writes it to the settings file.
    fn set_accent(&mut self, color: u32, save: bool, cx: &mut Context<Self>) {
        let changed = self.main_app.read(cx).settings.accent() != color;
        if changed {
            accent::set(color);
            cx.refresh_windows();
        }
        if changed || save {
            self.main_app.update(cx, |app, cx| {
                app.settings.set_accent(color);
                if save {
                    app.apply_settings_change(false, cx, |_, _, _| {});
                }
            });
        }
        cx.notify();
    }

    /// Like [`Self::set_accent`], and moves the picker there as well.
    fn choose_accent(&mut self, color: u32, cx: &mut Context<Self>) {
        self.accent_picker.hsv.follow(color);
        self.accent_picker.input.set_text(&accent::to_hex(color));
        self.input_error = None;
        self.set_accent(color, true, cx);
    }

    /// Enter in the hex input.
    pub(super) fn submit_accent_input(&mut self, cx: &mut Context<Self>) {
        match accent::parse_hex(&self.accent_picker.input.text) {
            Some(color) => {
                self.input_active = false;
                self.choose_accent(color, cx);
            }
            None => {
                let lang = self.main_app.read(cx).settings.language;
                self.input_error = Some(tr(lang, "settings.appearance.accent_invalid").to_string());
                cx.notify();
            }
        }
    }

    /// Takes over a complete colour while it is typed or pasted.
    pub(super) fn preview_accent_input(&mut self, cx: &mut Context<Self>) {
        let text = &self.accent_picker.input.text;
        if text.trim().trim_start_matches('#').len() == 6
            && let Some(color) = accent::parse_hex(text)
        {
            self.accent_picker.hsv.follow(color);
            self.set_accent(color, true, cx);
        }
    }

    fn drag_accent(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let picker = &mut self.accent_picker;
        let Some(part) = picker.dragging else {
            return;
        };
        let bounds = match part {
            Part::Field => picker.field_bounds.get(),
            Part::Hue => picker.hue_bounds.get(),
        };
        picker.hsv = moved(picker.hsv, part, fractions(position, bounds));
        let color = picker.hsv.to_rgb();
        picker.input.set_text(&accent::to_hex(color));
        self.set_accent(color, false, cx);
    }

    fn finish_accent_drag(&mut self, cx: &mut Context<Self>) {
        if self.accent_picker.dragging.take().is_some() {
            self.set_accent(self.accent_picker.hsv.to_rgb(), true, cx);
        }
    }

    pub(super) fn render_accent_row(
        &self,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = settings.language;
        let color = settings.accent();
        let open = self.accent_picker.open;

        let swatch = div()
            .id("accent-swatch")
            .relative()
            .w(px(36.0))
            .h(px(20.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(if open { 0xffffffaa } else { 0xffffff33 }))
            .hover(|s| s.border_color(rgba(0xffffffaa)))
            .bg(rgb(color))
            .cursor_pointer()
            .child(measure(&self.accent_picker.swatch_bounds))
            .on_click(cx.listener(|this, _, _, cx| {
                this.accent_picker.open = !this.accent_picker.open;
                this.close_accent_input(cx);
            }));

        setting_row(
            tr(lang, "settings.appearance.accent_title"),
            Some(tr(lang, "settings.appearance.accent_desc")),
            div()
                .child(swatch)
                .when(open, |el| el.child(self.render_accent_picker(settings, cx))),
        )
    }

    /// Leaves the hex input; it shows the current colour again.
    fn close_accent_input(&mut self, cx: &mut Context<Self>) {
        let color = self.main_app.read(cx).settings.accent();
        self.accent_picker.input.set_text(&accent::to_hex(color));
        self.input_active = false;
        self.input_error = None;
        cx.notify();
    }

    fn render_accent_picker(&self, settings: &AppSettings, cx: &mut Context<Self>) -> AnyElement {
        let lang = settings.language;
        let picker = &self.accent_picker;
        let Hsv { h, s, v } = picker.hsv;
        let pure = |h: f32| Hsv { h, s: 1.0, v: 1.0 }.to_rgb();

        let field = div()
            .id("accent-field")
            .relative()
            .w_full()
            .h(px(FIELD_HEIGHT))
            .rounded(px(8.0))
            .cursor(CursorStyle::Crosshair)
            .bg(linear_gradient(
                90.0,
                linear_color_stop(rgb(0xffffff), 0.0),
                linear_color_stop(rgb(pure(h)), 1.0),
            ))
            .on_mouse_down(MouseButton::Left, start_drag(Part::Field, cx))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(0x00000000), 0.0),
                        linear_color_stop(rgb(0x000000), 1.0),
                    )),
            )
            .child(measure(&picker.field_bounds))
            .child(
                thumb(picker.hsv.to_rgb())
                    .mt(px(-THUMB / 2.0))
                    .left(relative(s))
                    .top(relative(1.0 - v)),
            );

        let hue_bar = div()
            .id("accent-hue")
            .relative()
            .w_full()
            .h(px(HUE_HEIGHT))
            .flex()
            .flex_row()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, start_drag(Part::Hue, cx))
            .children((0..6).map(|sector| {
                let hue = |sector: i32| rgb(pure(sector as f32 / 6.0));
                div()
                    .flex_1()
                    .h_full()
                    .when(sector == 0, |el| el.rounded_l(px(HUE_HEIGHT / 2.0)))
                    .when(sector == 5, |el| el.rounded_r(px(HUE_HEIGHT / 2.0)))
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(hue(sector), 0.0),
                        linear_color_stop(hue(sector + 1), 1.0),
                    ))
            }))
            .child(measure(&picker.hue_bounds))
            .child(thumb(pure(h)).top_0().left(relative(h)));

        let hex_input = div().flex_1().min_w_0().child(
            text_input(
                "accent-hex",
                &picker.input,
                "#8B5CF6",
                self.input_active,
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.input_active {
                    this.input_active = true;
                    this.accent_picker.input.select_all();
                }
                cx.notify();
            })),
        );

        let reset = action_button(
            "accent-reset",
            tr(lang, "settings.appearance.accent_reset"),
            ButtonVariant::Secondary,
            cx.listener(|this, _, _, cx| {
                this.input_active = false;
                this.choose_accent(accent::DEFAULT, cx);
            }),
        );

        let swatch_bounds = picker.swatch_bounds.clone();
        let panel = div()
            .id("accent-picker")
            .occlude()
            .w(px(PICKER_WIDTH))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(px(10.0))
            .bg(rgb(CONTROL_PILL_BG))
            .border_1()
            .border_color(rgba(CARD_BORDER))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                // The swatch closes the picker itself.
                if !swatch_bounds.get().contains(&event.position) {
                    this.accent_picker.open = false;
                    this.close_accent_input(cx);
                }
            }))
            .child(field)
            .child(hue_bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(hex_input)
                    // Always takes its space, so nothing moves while dragging.
                    .child(
                        div()
                            .flex_shrink_0()
                            .when(settings.accent() == accent::DEFAULT, |el| el.invisible())
                            .child(reset),
                    ),
            )
            .when_some(self.input_error.clone(), |el, error| {
                el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(error))
            })
            .when(picker.dragging.is_some(), |el| {
                el.child(self.accent_drag_listener(cx))
            });

        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .attach(picker.swatch_bounds.get(), Anchor::BottomRight)
                .offset(point(px(0.0), px(6.0)))
                .child(panel),
        )
        .into_any_element()
    }

    /// Follows the mouse wherever it goes: hover-based listeners lose it outside the picker.
    fn accent_drag_listener(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let settings_window = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let moving = settings_window.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moving.update(cx, |this, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.drag_accent(event.position, cx);
                            } else {
                                // Released where the window did not see it.
                                this.finish_accent_drag(cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = settings_window.update(cx, |this, cx| this.finish_accent_drag(cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

#[cfg(test)]
mod tests {
    // `gpui::*` brings its own `test` attribute.
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn fractions_stay_inside_the_area() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(200.0), px(100.0)));
        assert_eq!(fractions(point(px(110.0), px(45.0)), bounds), (0.5, 0.25));
        assert_eq!(fractions(point(px(-5.0), px(500.0)), bounds), (0.0, 1.0));
        let unmeasured = Bounds::default();
        assert_eq!(fractions(point(px(0.0), px(0.0)), unmeasured), (0.0, 0.0));
    }

    #[test]
    fn each_part_changes_only_its_own_values() {
        let hsv = Hsv {
            h: 0.3,
            s: 0.4,
            v: 0.5,
        };
        assert_eq!(
            moved(hsv, Part::Field, (1.0, 0.25)),
            Hsv {
                h: 0.3,
                s: 1.0,
                v: 0.75
            }
        );
        assert_eq!(moved(hsv, Part::Hue, (0.9, 0.0)), Hsv { h: 0.9, ..hsv });
    }
}
