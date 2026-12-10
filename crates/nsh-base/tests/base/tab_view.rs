//! `nsh/mobile`'s `TabView` outside iOS: the selected tab's stack shows,
//! the others stay rendered out of sight and keep their pages and state.

use std::time::Duration;

use nsh_base::{nav_page, nav_stack};
use nsh_core::{
    Size,
    mobile::{TabBarItem, tab_view},
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

/// A button selecting tab `index`, `id:<name>`.
fn select(name: &str, selected: Signal<u32>, index: u32) -> View {
    view()
        .test_id(name)
        .w(px(20.0))
        .h(px(20.0))
        .on_press(move || selected.set(index))
}

/// An inbox tab counting presses and a search tab.
#[component]
fn Tabs() -> impl IntoElement {
    let selected = signal(0_u32);
    let presses = signal(0_u32);
    view()
        .size_full()
        .child(
            view()
                .flex_row()
                .child(select("inbox", selected, 0))
                .child(select("search", selected, 1)),
        )
        .child(
            tab_view()
                .flex_1()
                .items(vec![TabBarItem::new("Inbox"), TabBarItem::new("Search")])
                .selected_index(selected)
                .on_change(move |index: &u32| selected.set(*index))
                .render_tab(move |index: &u32| match *index {
                    0 => nav_stack()
                        .child(
                            nav_page().title("Inbox").child(
                                view()
                                    .flex_1()
                                    .child(text(move || format!("Presses {}", presses.get())))
                                    .child(
                                        view()
                                            .test_id("press")
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .on_press(move || presses.update(|n| *n += 1)),
                                    ),
                            ),
                        )
                        .into_element(),
                    _ => nav_stack()
                        .child(nav_page().title("Search").child(text("Search page")))
                        .into_element(),
                }),
        )
}

fn start() -> Headless {
    let mut config = EngineConfig {
        viewport: Size::new(px(800.0), px(600.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<Tabs>())
    };
    config.environment.os = Os::MacOs;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).expect("the engine starts");
    app.first_render().unwrap();
    app
}

#[test]
fn the_selected_tab_shows_and_the_others_keep_their_state() {
    let mut app = start();
    app.wait_for("Presses 0").unwrap();
    assert!(!app.shows("Search page"));
    app.press("id:press").unwrap();
    app.wait_for("Presses 1").unwrap();
    app.press("id:search").unwrap();
    app.wait_for("Search page").unwrap();
    app.wait_for_gone("Presses 1", Duration::from_secs(2))
        .unwrap();
    // Back on the inbox: its page and its state are the ones it had.
    app.press("id:inbox").unwrap();
    app.wait_for("Presses 1").unwrap();
    assert!(!app.shows("Search page"));
}
