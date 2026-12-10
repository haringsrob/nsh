//! `nsh/mobile`'s `TabView` on iOS and Mac Catalyst: a `UITabBarController`
//! (`nsh_core::platform::TAB_VIEW_COMPONENT`) whose tabs are the navigation
//! controllers of the `NavStack`s the view places in its tab wrappers,
//! before the component's container (`nsh-core`'s `mobile.rs` describes the
//! component's props and events).
//!
//! The system owns the bar: it places it (along the bottom, or in the side
//! bar of a device that keeps one, such as the iPhone Duo's outer display,
//! where the header's buttons join it), hides it while a page pushed with
//! `hidesBottomBarWhenPushed` shows, and goes back to a tab's first page
//! when the selected tab is chosen again. A bar the app places itself
//! (`TabBar`, a bare `UITabBar`) gets none of this. Each tab keeps its
//! stack's own navigation controller, so its pages keep the system header,
//! swipe back and their state while another tab shows.
//!
//! The mounter adopts the stacks (`sync_tab_view` in `mount.rs`), as it
//! adopts a `SplitView`'s columns: a stack joins the controller as a split's
//! column does (`StackHost::join_split`) and takes its navigation
//! controller back when it leaves.

use std::cell::{Cell, RefCell};

use dispatch2::MainThreadBound;
use nsh_core::{JsonValue, NodeId};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    UIColor, UIResponder, UIScreen, UITabBarController, UITabBarControllerDelegate, UITabBarItem,
    UITraitEnvironment, UIView, UIViewAutoresizing, UIViewController,
};

use crate::{
    mount::SharedMounter,
    system_tab_bar::{SvgIcons, draw_svgs, make_items, parse_items, parse_tint, put_drawn},
};

pub(crate) struct TabIvars {
    /// The native component's node: the controller's events go to it.
    id: NodeId,
    mounter: SharedMounter,
    /// The tabs' items, in order: each tab's controller shows its own, so
    /// an icon drawn later updates the bar in place.
    items: RefCell<Vec<Retained<UITabBarItem>>>,
    /// Identifies the list an outstanding icon batch belongs to.
    icon_generation: Cell<u64>,
    /// The drawn SVG icons of the current tabs ([`SvgIcons`]).
    svg_icons: RefCell<SvgIcons>,
}

define_class!(
    /// The tab bar controller of a `TabView`, its own delegate.
    #[unsafe(super(UITabBarController, UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TabIvars]
    pub(crate) struct TabController;

    unsafe impl NSObjectProtocol for TabController {}

    unsafe impl UITabBarControllerDelegate for TabController {
        /// The user chose a tab (the one shown, chosen again, goes back to
        /// its first page: UIKit pops its stack, which reports the pages).
        #[unsafe(method(tabBarController:didSelectViewController:))]
        fn did_select(&self, _tabs: &UITabBarController, _selected: &UIViewController) {
            let index = self.selectedIndex();
            let id = self.ivars().id;
            // Delegate callbacks can come while a batch is applied (setting
            // the selection): the app's selection is already the one shown.
            if let Ok(mut m) = self.ivars().mounter.get(self.mtm()).try_borrow_mut()
                && let Some(m) = m.as_mut()
            {
                m.tab_view_selected(id, index);
            }
        }
    }
);

impl TabController {
    fn new(mtm: MainThreadMarker, id: NodeId, mounter: SharedMounter) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TabIvars {
            id,
            mounter,
            items: RefCell::default(),
            icon_generation: Cell::new(0),
            svg_icons: RefCell::default(),
        });
        // SAFETY: UITabBarController's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // The controller is its own delegate (held weakly).
        this.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        this
    }
}

/// A `TabView`'s tab bar controller, the stacks of its tabs and what the
/// app asks for.
pub(crate) struct TabHost {
    /// The view the component's container shows: the controller's view
    /// fills it.
    pub(crate) holder: Retained<UIView>,
    pub(crate) controller: Retained<TabController>,
    /// The stacks of the tabs, in order, as the controller shows them
    /// (`None`: a tab whose content is no stack, shown empty).
    pub(crate) tabs: Vec<Option<NodeId>>,
    /// The controllers the tabs show: the stacks' navigation controllers,
    /// an empty one for a tab without a stack.
    shown: Vec<Retained<UIViewController>>,
    /// The tab the app selects.
    selected: usize,
    /// The bar out of sight.
    hidden: bool,
    mtm: MainThreadMarker,
}

impl TabHost {
    pub(crate) fn new(mtm: MainThreadMarker, id: NodeId, mounter: SharedMounter) -> Self {
        let holder = UIView::new(mtm);
        holder.setAutoresizingMask(
            UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
        );
        let controller = TabController::new(mtm, id, mounter);
        if let Some(view) = controller.view() {
            view.setAutoresizingMask(
                UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
            );
            view.setFrame(holder.bounds());
            holder.addSubview(&view);
        }
        Self {
            holder,
            controller,
            tabs: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            hidden: false,
            mtm,
        }
    }

    /// Takes prop `name` of the component (`items`, `selectedIndex`,
    /// `hidden`, `tint`).
    pub(crate) fn set_prop(&mut self, name: &str, value: Option<&JsonValue>) {
        match name {
            "items" => {
                let tabs = value
                    .and_then(JsonValue::as_array)
                    .map(|items| parse_items(items))
                    .unwrap_or_default();
                self.rebuild_items(tabs);
            }
            "selectedIndex" => {
                self.selected = value.and_then(JsonValue::as_u64).unwrap_or(0) as usize;
                self.apply_selection();
            }
            "hidden" => {
                self.hidden = value.and_then(JsonValue::as_bool).unwrap_or(false);
                self.apply_hidden();
            }
            "tint" => {
                let tint = parse_tint(value).map(|c| {
                    let (r, g, b, a) = c.to_f64();
                    UIColor::colorWithRed_green_blue_alpha(r, g, b, a)
                });
                // The bar draws its selected tab in its `tintColor`.
                // SAFETY: a plain setter on the main thread; `None` restores
                // the inherited tint.
                unsafe { self.controller.tabBar().setTintColor(tint.as_deref()) };
            }
            _ => {}
        }
    }

    /// Makes the tabs' items and gives each tab its own, drawing their SVG
    /// icons in the background.
    fn rebuild_items(&mut self, tabs: Vec<crate::system_tab_bar::Tab>) {
        let ivars = self.controller.ivars();
        let generation = ivars.icon_generation.get().wrapping_add(1);
        ivars.icon_generation.set(generation);
        let scale = self.display_scale();
        let cached = ivars.svg_icons.take();
        let (items, drawn, pending) = make_items(self.mtm, tabs, scale, &cached);
        ivars.svg_icons.replace(drawn);
        *ivars.items.borrow_mut() = items;
        self.apply_items();
        let controller = MainThreadBound::new(Weak::new(&*self.controller), self.mtm);
        draw_svgs(pending, scale, move |mtm, images| {
            let Some(controller) = controller.into_inner(mtm).load() else {
                return;
            };
            let ivars = controller.ivars();
            if ivars.icon_generation.get() == generation {
                put_drawn(
                    &ivars.items.borrow(),
                    &mut ivars.svg_icons.borrow_mut(),
                    scale,
                    images,
                );
            }
        });
    }

    /// Shows `stacks` (each tab's navigation controller, `None` for a tab
    /// with no stack) as the controller's tabs, with their items and the
    /// app's selection.
    pub(crate) fn show_tabs(
        &mut self,
        tabs: Vec<Option<NodeId>>,
        controllers: Vec<Retained<UIViewController>>,
    ) {
        let array = NSArray::from_retained_slice(&controllers);
        self.controller.setViewControllers(Some(&array));
        self.tabs = tabs;
        self.shown = controllers;
        self.apply_items();
        self.apply_selection();
    }

    /// An empty controller for a tab whose content is no stack.
    pub(crate) fn empty_tab(&self) -> Retained<UIViewController> {
        UIViewController::new(self.mtm)
    }

    fn apply_items(&self) {
        let items = self.controller.ivars().items.borrow();
        for (index, controller) in self.shown.iter().enumerate() {
            // SAFETY: setting a controller's own tab bar item on the main
            // thread; the item is retained by the controller.
            unsafe { controller.setTabBarItem(items.get(index).map(|item| &**item)) };
        }
    }

    fn apply_selection(&self) {
        if self.selected < self.shown.len() && self.controller.selectedIndex() != self.selected {
            self.controller.setSelectedIndex(self.selected);
        }
    }

    fn apply_hidden(&self) {
        // iOS 18's `setTabBarHidden:animated:` hides the bar wherever the
        // system put it (a sidebar, a side bar); before it, the bar itself.
        // SAFETY: asking whether the controller answers a selector.
        let modern: bool = unsafe {
            msg_send![&*self.controller, respondsToSelector: sel!(setTabBarHidden:animated:)]
        };
        if modern {
            self.controller.setTabBarHidden_animated(self.hidden, false);
        } else {
            self.controller.tabBar().setHidden(self.hidden);
        }
    }

    /// Makes the controller a child of the controller showing the view
    /// (appearance callbacks, traits, rotation), once it is in a window.
    pub(crate) fn contain(&self) {
        let controller = &self.controller;
        if controller.parentViewController().is_some() || self.holder.window().is_none() {
            return;
        }
        let Some(parent) = crate::navigation::controller_of(&self.holder) else {
            return;
        };
        parent.addChildViewController(controller);
        controller.didMoveToParentViewController(Some(&parent));
    }

    /// Lets the controller go (the component's node went).
    pub(crate) fn release(&mut self) {
        let none: Retained<NSArray<UIViewController>> = NSArray::new();
        self.controller.setViewControllers(Some(&none));
        self.controller.willMoveToParentViewController(None);
        if let Some(view) = self.controller.viewIfLoaded() {
            view.removeFromSuperview();
        }
        self.controller.removeFromParentViewController();
        self.holder.removeFromSuperview();
    }

    /// The display scale icons are drawn at: the controller's, the screen's
    /// before it has inherited its window's traits.
    fn display_scale(&self) -> f64 {
        // SAFETY: reading the controller's traits on the main thread.
        let scale = unsafe { self.controller.traitCollection().displayScale() };
        if scale > 0.0 {
            return scale;
        }
        #[allow(deprecated)]
        UIScreen::mainScreen(self.mtm).scale()
    }
}
