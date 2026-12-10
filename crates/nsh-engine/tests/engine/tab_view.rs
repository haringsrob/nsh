//! `nsh/mobile`'s `TabView` through the JS glue: on iOS each tab's stack,
//! rendered by the app's `renderTab`, and a native `UITabBarController`
//! component (`nsh/tab-view`) with the tabs and the selection as data, the
//! user's choice coming back as `onChange`; on Android the system's tab bar
//! under the selected tab.

use crossbeam_channel::Receiver;
use nsh_core::{
    EventKind, EventPayload, MountBatch, MountItem, ViewKind,
    platform::{Os, TAB_BAR_COMPONENT, TAB_VIEW_COMPONENT},
};
use nsh_engine::{Engine, Environment};

use crate::components::{shows, start_with, until};

const APP: &str = r#"import { mount, signal, Text } from "nsh";
import { createNavStack, NavPage, NavStack } from "nsh/base";
import { TabView } from "nsh/mobile";

const inbox = createNavStack(["inbox"]);
const search = createNavStack(["search"]);
const selected = signal(0);

mount(() => (
  <TabView
    items={[{ title: "Inbox", icon: "tray" }, { title: "Search" }]}
    selectedIndex={selected()}
    onChange={({ index }: { index: number }) => selected.set(index)}
    renderTab={(index: number) =>
      index === 0
        ? <NavStack state={inbox}>{() => <NavPage title="Inbox"><Text>Inbox page</Text></NavPage>}</NavStack>
        : <NavStack state={search}>{() => <NavPage title="Search"><Text>Search page</Text></NavPage>}</NavStack>}
  />
));
"#;

fn start(os: Os) -> (Engine, Receiver<MountBatch>) {
    start_with(
        APP,
        Environment {
            os,
            ..Environment::default()
        },
        None,
        None,
    )
}

/// The node of the native component named `name`.
fn component(batches: &[MountBatch], wanted: &str) -> Option<u32> {
    batches
        .iter()
        .flat_map(|b| &b.items)
        .find_map(|item| match item {
            MountItem::Component { id, name } if &**name == wanted => Some(*id),
            _ => None,
        })
}

/// Component `id`'s prop `key`, as last sent in `batches`.
fn prop<'a>(
    batches: impl IntoIterator<Item = &'a MountBatch>,
    id: u32,
    key: &str,
) -> Option<serde_json::Value> {
    batches
        .into_iter()
        .flat_map(|b| &b.items)
        .filter_map(|item| match item {
            MountItem::ComponentProps { id: c, props } if *c == id => Some(props),
            _ => None,
        })
        .flatten()
        .filter(|(name, _)| &**name == key)
        .last()
        .and_then(|(_, value)| value.clone())
}

fn stack_count(batches: &[MountBatch]) -> usize {
    batches
        .iter()
        .flat_map(|b| &b.items)
        .filter(|item| {
            matches!(
                item,
                MountItem::Create {
                    kind: ViewKind::Stack,
                    ..
                }
            )
        })
        .count()
}

/// On iOS every tab's stack is made, and the tab bar controller takes the
/// tabs and the selection; the user's choice reaches `onChange`, whose new
/// `selectedIndex` goes back to the controller.
#[test]
fn on_ios_the_tabs_are_stacks_of_the_systems_tab_bar_controller() {
    let (engine, rx) = start(Os::Ios);
    let mut seen = until(&rx, |b| shows(b, "Search page"));
    if component(&seen, TAB_VIEW_COMPONENT).is_none() {
        seen.extend(until(&rx, |b| {
            b.items.iter().any(|item| matches!(item, MountItem::Component { name, .. } if &**name == TAB_VIEW_COMPONENT))
        }));
    }
    let tabs = component(&seen, TAB_VIEW_COMPONENT).expect("the tab bar controller");
    assert!(seen.iter().any(|b| shows(b, "Inbox page")));
    assert_eq!(stack_count(&seen), 2);
    assert!(component(&seen, TAB_BAR_COMPONENT).is_none());
    assert_eq!(
        prop(&seen, tabs, "items"),
        Some(serde_json::json!([{ "title": "Inbox", "icon": "tray" }, { "title": "Search" }]))
    );
    assert_eq!(
        prop(&seen, tabs, "selectedIndex"),
        Some(serde_json::json!(0))
    );
    assert_eq!(prop(&seen, tabs, "hidden"), Some(serde_json::json!(false)));

    engine.control().dispatch_event(
        tabs,
        EventKind::NativeEvent,
        EventPayload::Native {
            name: "change".into(),
            data: serde_json::json!(1),
        },
    );
    until(&rx, |b| {
        prop([b], tabs, "selectedIndex") == Some(serde_json::json!(1))
    });
}

/// On Android the selected tab shows over the system's tab bar.
#[test]
fn on_android_the_tabs_sit_over_the_systems_tab_bar() {
    let (_engine, rx) = start(Os::Android);
    let batches = until(&rx, |b| {
        b.items.iter().any(|item| matches!(item, MountItem::Component { name, .. } if &**name == TAB_BAR_COMPONENT))
    });
    let bar = component(&batches, TAB_BAR_COMPONENT).expect("the system tab bar");
    assert!(component(&batches, TAB_VIEW_COMPONENT).is_none());
    assert_eq!(
        prop(&batches, bar, "items"),
        Some(serde_json::json!([{ "title": "Inbox", "icon": "tray" }, { "title": "Search" }]))
    );
}
