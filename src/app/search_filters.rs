use crate::*;

impl NosTubeApp {
    pub(crate) fn active_search_filter_count(&self) -> usize {
        let options = &self.search_options;
        let mut count = 0;
        if options.search_type != SearchType::All {
            count += 1;
        }
        if options.duration != SearchDuration::Any {
            count += 1;
        }
        if options.date != SearchDate::Any {
            count += 1;
        }
        if options.sort != SearchSort::Relevance {
            count += 1;
        }
        count += options.features.len();
        count
    }

    pub(crate) fn render_active_filter_chips(
        &self,
        id_prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.settings.language;
        let options = &self.search_options;
        let mut chips: Vec<AnyElement> = Vec::new();
        let make_chip = |suffix: &'static str,
                         label: String,
                         on_clear: Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                         cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("{id_prefix}-{suffix}")))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(rgba(0x8b5cf624))
                .border_1()
                .border_color(rgb(BORDER_VIOLET))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(ACCENT_VIOLET_TEXT))
                .hover(|s| s.bg(rgba(0x8b5cf636)))
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .on_click(cx.listener(move |this, _, _, cx| on_clear(this, cx)))
                .child(label)
                .child(icons::icon(icons::Icon::X, 10.0))
                .into_any_element()
        };

        if options.search_type != SearchType::All {
            let label = match options.search_type {
                SearchType::All => "",
                SearchType::Videos => tr(lang, "common.videos"),
                SearchType::Shorts => tr(lang, "common.shorts"),
                SearchType::Audio => tr(lang, "filters.type.audio"),
            };
            chips.push(make_chip(
                "type",
                label.to_string(),
                Box::new(|this, cx| {
                    this.update_search_options(|o| o.search_type = SearchType::All, cx)
                }),
                cx,
            ));
        }
        if options.duration != SearchDuration::Any {
            let label = match options.duration {
                SearchDuration::Any => "",
                SearchDuration::Short => tr(lang, "filters.duration.short"),
                SearchDuration::Medium => tr(lang, "filters.duration.medium"),
                SearchDuration::Long => tr(lang, "filters.duration.long"),
            };
            chips.push(make_chip(
                "duration",
                label.to_string(),
                Box::new(|this, cx| {
                    this.update_search_options(|o| o.duration = SearchDuration::Any, cx)
                }),
                cx,
            ));
        }
        if options.date != SearchDate::Any {
            let label = match options.date {
                SearchDate::Any => "",
                SearchDate::Today => tr(lang, "filters.date.today"),
                SearchDate::Week => tr(lang, "filters.date.week"),
                SearchDate::Month => tr(lang, "filters.date.month"),
                SearchDate::Year => tr(lang, "filters.date.year"),
            };
            chips.push(make_chip(
                "date",
                label.to_string(),
                Box::new(|this, cx| this.update_search_options(|o| o.date = SearchDate::Any, cx)),
                cx,
            ));
        }
        if options.sort != SearchSort::Relevance {
            let label = match options.sort {
                SearchSort::Relevance => "",
                SearchSort::Newest => tr(lang, "filters.sort.newest"),
                SearchSort::Oldest => tr(lang, "filters.sort.oldest"),
                SearchSort::Duration => tr(lang, "filters.sort.duration"),
            };
            chips.push(make_chip(
                "sort",
                label.to_string(),
                Box::new(|this, cx| {
                    this.update_search_options(|o| o.sort = SearchSort::Relevance, cx)
                }),
                cx,
            ));
        }
        for feature in &options.features {
            let feat = *feature;
            let (suffix, label) = match feat {
                SearchFeature::Captions => ("feat-cc", tr(lang, "filters.feature.captions")),
                SearchFeature::Hd => ("feat-hd", tr(lang, "filters.feature.hd")),
                SearchFeature::Nostr => ("feat-nostr", tr(lang, "filters.feature.nostr")),
            };
            chips.push(make_chip(
                suffix,
                label.to_string(),
                Box::new(move |this, cx| {
                    this.update_search_options(|o| o.features.retain(|f| *f != feat), cx);
                }),
                cx,
            ));
        }

        if chips.is_empty() {
            None
        } else {
            Some(
                div()
                    .px_3()
                    .py_1p5()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .children(chips)
                    .into_any_element(),
            )
        }
    }

    fn render_filter_chip<F>(
        &self,
        id: String,
        label: &str,
        active: bool,
        on_click: F,
        cx: &mut Context<Self>,
    ) -> AnyElement
    where
        F: Fn(&mut Self, &mut Context<Self>) + 'static,
    {
        div()
            .id(SharedString::from(id))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(if active {
                rgba(0x8b5cf628)
            } else {
                rgb(BG_BUTTON)
            })
            .border_1()
            .border_color(if active {
                rgb(ACCENT_VIOLET)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                rgb(ACCENT_VIOLET_TEXT)
            } else {
                rgb(TEXT_SECONDARY)
            })
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub(crate) fn render_search_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let options = self.search_options.clone();
        let type_row = vec![
            self.render_filter_chip(
                "filter-type-all".into(),
                tr(lang, "filters.type.all"),
                options.search_type == SearchType::All,
                |this, cx| {
                    this.update_search_options(|o| o.search_type = SearchType::All, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-type-videos".into(),
                tr(lang, "common.videos"),
                options.search_type == SearchType::Videos,
                |this, cx| {
                    this.update_search_options(|o| o.search_type = SearchType::Videos, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-type-shorts".into(),
                tr(lang, "common.shorts"),
                options.search_type == SearchType::Shorts,
                |this, cx| {
                    this.update_search_options(|o| o.search_type = SearchType::Shorts, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-type-audio".into(),
                tr(lang, "filters.type.audio"),
                options.search_type == SearchType::Audio,
                |this, cx| {
                    this.update_search_options(|o| o.search_type = SearchType::Audio, cx);
                },
                cx,
            ),
        ];

        let duration_row = vec![
            self.render_filter_chip(
                "filter-duration-any".into(),
                tr(lang, "filters.any"),
                options.duration == SearchDuration::Any,
                |this, cx| {
                    this.update_search_options(|o| o.duration = SearchDuration::Any, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-duration-short".into(),
                tr(lang, "filters.duration.short"),
                options.duration == SearchDuration::Short,
                |this, cx| {
                    this.update_search_options(|o| o.duration = SearchDuration::Short, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-duration-medium".into(),
                tr(lang, "filters.duration.medium"),
                options.duration == SearchDuration::Medium,
                |this, cx| {
                    this.update_search_options(|o| o.duration = SearchDuration::Medium, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-duration-long".into(),
                tr(lang, "filters.duration.long"),
                options.duration == SearchDuration::Long,
                |this, cx| {
                    this.update_search_options(|o| o.duration = SearchDuration::Long, cx);
                },
                cx,
            ),
        ];

        let date_row = vec![
            self.render_filter_chip(
                "filter-date-any".into(),
                tr(lang, "filters.any"),
                options.date == SearchDate::Any,
                |this, cx| {
                    this.update_search_options(|o| o.date = SearchDate::Any, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-date-today".into(),
                tr(lang, "filters.date.today"),
                options.date == SearchDate::Today,
                |this, cx| {
                    this.update_search_options(|o| o.date = SearchDate::Today, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-date-week".into(),
                tr(lang, "filters.date.week"),
                options.date == SearchDate::Week,
                |this, cx| {
                    this.update_search_options(|o| o.date = SearchDate::Week, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-date-month".into(),
                tr(lang, "filters.date.month"),
                options.date == SearchDate::Month,
                |this, cx| {
                    this.update_search_options(|o| o.date = SearchDate::Month, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-date-year".into(),
                tr(lang, "filters.date.year"),
                options.date == SearchDate::Year,
                |this, cx| {
                    this.update_search_options(|o| o.date = SearchDate::Year, cx);
                },
                cx,
            ),
        ];

        let sort_row = vec![
            self.render_filter_chip(
                "filter-sort-relevance".into(),
                tr(lang, "filters.sort.relevance"),
                options.sort == SearchSort::Relevance,
                |this, cx| {
                    this.update_search_options(|o| o.sort = SearchSort::Relevance, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-sort-newest".into(),
                tr(lang, "filters.sort.newest"),
                options.sort == SearchSort::Newest,
                |this, cx| {
                    this.update_search_options(|o| o.sort = SearchSort::Newest, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-sort-oldest".into(),
                tr(lang, "filters.sort.oldest"),
                options.sort == SearchSort::Oldest,
                |this, cx| {
                    this.update_search_options(|o| o.sort = SearchSort::Oldest, cx);
                },
                cx,
            ),
            self.render_filter_chip(
                "filter-sort-duration".into(),
                tr(lang, "filters.sort.duration"),
                options.sort == SearchSort::Duration,
                |this, cx| {
                    this.update_search_options(|o| o.sort = SearchSort::Duration, cx);
                },
                cx,
            ),
        ];

        let feature_chip =
            |feature: SearchFeature, id_label: &str, label: &str, cx: &mut Context<Self>| {
                let active = options.features.contains(&feature);
                self.render_filter_chip(
                    format!("filter-feature-{id_label}"),
                    label,
                    active,
                    move |this, cx| {
                        this.update_search_options(
                            |o| {
                                if let Some(pos) = o.features.iter().position(|f| *f == feature) {
                                    o.features.remove(pos);
                                } else {
                                    o.features.push(feature);
                                }
                            },
                            cx,
                        );
                    },
                    cx,
                )
            };
        let feature_row = vec![
            feature_chip(
                SearchFeature::Captions,
                "Captions",
                tr(lang, "filters.feature.captions"),
                cx,
            ),
            feature_chip(SearchFeature::Hd, "HD", tr(lang, "filters.feature.hd"), cx),
            feature_chip(
                SearchFeature::Nostr,
                "Nostr-native",
                tr(lang, "filters.feature.nostr_native"),
                cx,
            ),
        ];

        let row = |label: &str, chips: Vec<AnyElement>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(74.0))
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_MUTED))
                        .child(label.to_string()),
                )
                .child(div().flex().flex_row().flex_wrap().gap_1().children(chips))
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .w_full()
            .px_4()
            .py_3()
            .bg(rgb(0x101017))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(row(tr(lang, "filters.row.type"), type_row))
            .child(row(tr(lang, "filters.row.duration"), duration_row))
            .child(row(tr(lang, "filters.row.date"), date_row))
            .child(row(tr(lang, "filters.row.sort"), sort_row))
            .child(row(tr(lang, "filters.row.features"), feature_row))
            .when(self.active_search_filter_count() > 0, |el| {
                el.child(
                    div().flex().flex_row().justify_end().child(
                        div()
                            .id("filter-reset-btn")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.update_search_options(|o| *o = SearchOptions::default(), cx);
                            }))
                            .child(tr(lang, "filters.reset")),
                    ),
                )
            })
            .into_any_element()
    }

    pub(crate) fn render_search_box(
        &self,
        id_prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let placeholder = tr(lang, "search.placeholder");
        let focused = self.search_focused;
        let has_text = !self.search_input.is_empty();
        let display_text = if focused {
            if has_text {
                format!("{}|", self.search_input)
            } else {
                format!("| {placeholder}")
            }
        } else if has_text {
            self.search_input.clone()
        } else {
            placeholder.to_string()
        };
        let text_color = if has_text {
            rgb(TEXT_PRIMARY)
        } else if focused {
            rgb(TEXT_SECONDARY)
        } else {
            rgb(TEXT_MUTED)
        };

        div()
            .id(id_prefix)
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x0e0e15))
            .border_1()
            .border_color(if focused {
                rgb(ACCENT_VIOLET)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.search_focused = true;
                this.focus_handle.focus(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(text_color)
                    .truncate()
                    .child(display_text),
            )
            .child({
                let is_offline = self.settings.search_mode == settings::SearchMode::Offline;
                let mode_label = if is_offline {
                    tr(lang, "search.mode_offline")
                } else {
                    tr(lang, "search.mode_online")
                };
                div()
                    .id((id_prefix, 2usize))
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(if is_offline {
                        rgba(0xf59e0b24)
                    } else {
                        rgba(0x8b5cf624)
                    })
                    .hover(|s| s.bg(rgba(0xffffff18)))
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_offline {
                        rgb(0xfcd34d)
                    } else {
                        rgb(ACCENT_VIOLET_TEXT)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        let next_mode = match this.settings.search_mode {
                            settings::SearchMode::Online => settings::SearchMode::Offline,
                            settings::SearchMode::Offline => settings::SearchMode::Online,
                        };
                        this.apply_settings_change(false, cx, |s, _, _| {
                            s.search_mode = next_mode;
                        });
                        if matches!(this.browse_mode, BrowseMode::Search(_) | BrowseMode::Tag(_)) {
                            this.reload_current_list(cx);
                        }
                        cx.notify();
                    }))
                    .child(mode_label)
            })
            .when(has_text, |el| {
                el.child(
                    div()
                        .id((id_prefix, 1usize))
                        .flex_shrink_0()
                        .px_1()
                        .rounded_sm()
                        .hover(|s| s.bg(rgba(0xffffff14)))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.clear_search(cx);
                        }))
                        .child(icons::icon(icons::Icon::X, 12.0)),
                )
            })
            .into_any_element()
    }
}
