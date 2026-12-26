//! The menu bar. Only macOS shows it.

use crate::*;

/// Set anew whenever a check mark changes.
pub(crate) fn menus(lang: Language, keep_on_top: bool, mini_player: bool) -> Vec<Menu> {
    vec![
        Menu::new(APP_NAME).items([
            MenuItem::action(tr(lang, "menu.account"), OpenAccountAction),
            MenuItem::action(tr(lang, "menu.settings"), OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(tr(lang, "menu.services"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.quit"), QuitApp),
        ]),
        Menu::new(tr(lang, "menu.file")).items([
            MenuItem::action(tr(lang, "menu.open_clipboard"), PastePlayAction),
            MenuItem::action(tr(lang, "menu.refresh_feed"), RefreshFeedAction),
        ]),
        Menu::new(tr(lang, "menu.playback")).items([
            MenuItem::action(tr(lang, "menu.play_pause"), TogglePlayPauseAction),
            MenuItem::action(tr(lang, "menu.mute_unmute"), ToggleMuteAction),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.cast"), CastAction),
        ]),
        Menu::new(tr(lang, "menu.view")).items([
            MenuItem::action(tr(lang, "menu.search"), FocusSearchAction),
            MenuItem::separator(),
            MenuItem::action(
                tr(lang, "menu.toggle_info_sidebar"),
                ToggleInfoSidebarAction,
            ),
            MenuItem::action(tr(lang, "menu.toggle_browse_grid"), ToggleBrowseGridAction),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.toggle_fullscreen"), ToggleFullscreenAction),
            MenuItem::action(tr(lang, "menu.mini_player"), ToggleMiniPlayerAction)
                .checked(mini_player),
            MenuItem::action(tr(lang, "menu.keep_on_top"), ToggleKeepOnTopAction)
                .checked(keep_on_top),
            MenuItem::separator(),
            MenuItem::action(i18n::shortcuts::tr(lang, "title"), ShowShortcutsAction),
        ]),
    ]
}
