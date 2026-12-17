//! [`IconButton`] — a `gtk::Button` whose child is a `gtk::Image` loaded
//! from `aletheia-icons`, that swaps between the icon pack's gray
//! (`IconVariant::Default`) and orange (`IconVariant::Accent`) colorway on
//! hover and when explicitly toggled on (e.g. the Bold button in the
//! editor toolbar while the cursor is inside bold text).
//!
//! We swap the actual image resource (rather than trying to recolor one
//! image via CSS) because the icon pack ships both colorways as separate
//! flat-color SVGs — see `aletheia-icons`'s crate docs for why.

use aletheia_icons::{IconName, IconVariant};
use gtk::prelude::*;
use gtk::{EventControllerMotion, Image};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
pub struct IconButton {
    pub widget: gtk::Button,
    image: Image,
    icon: IconName,
    toggled: Rc<Cell<bool>>,
}

impl IconButton {
    pub fn new(icon: IconName) -> Self {
        Self::with_size(icon, 16)
    }

    pub fn with_size(icon: IconName, px: i32) -> Self {
        let image = Image::from_resource(&icon.resource_path(IconVariant::Default));
        image.set_pixel_size(px);
        let widget = gtk::Button::builder()
            .child(&image)
            .css_classes(["al-titlebar-icon-button"])
            .build();

        let toggled = Rc::new(Cell::new(false));

        let motion = EventControllerMotion::new();
        {
            let image = image.clone();
            let toggled = toggled.clone();
            motion.connect_enter(move |_, _, _| {
                if !toggled.get() {
                    image.set_resource(Some(&icon.resource_path(IconVariant::Accent)));
                }
            });
        }
        {
            let image = image.clone();
            let toggled = toggled.clone();
            motion.connect_leave(move |_| {
                if !toggled.get() {
                    image.set_resource(Some(&icon.resource_path(IconVariant::Default)));
                }
            });
        }
        widget.add_controller(motion);

        Self {
            widget,
            image,
            icon,
            toggled,
        }
    }

    /// Force the accent (orange) colorway on, independent of hover state
    /// — used for "this toolbar button's formatting is active at the
    /// cursor" and for the selected row's icon in the sidebar/note list.
    pub fn set_toggled(&self, on: bool) {
        self.toggled.set(on);
        let variant = if on {
            IconVariant::Accent
        } else {
            IconVariant::Default
        };
        self.image
            .set_resource(Some(&self.icon.resource_path(variant)));
        if on {
            self.widget.add_css_class("toggled");
        } else {
            self.widget.remove_css_class("toggled");
        }
    }

    pub fn connect_clicked(&self, f: impl Fn(&gtk::Button) + 'static) {
        self.widget.connect_clicked(f);
    }

    pub fn set_css_classes(&self, classes: &[&str]) {
        self.widget.set_css_classes(classes);
    }

    pub fn set_tooltip(&self, text: &str) {
        self.widget.set_tooltip_text(Some(text));
    }
}

impl AsRef<gtk::Widget> for IconButton {
    fn as_ref(&self) -> &gtk::Widget {
        self.widget.upcast_ref()
    }
}
