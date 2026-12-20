// SPDX-License-Identifier: MIT
//! Native freedesktop/KDE StatusNotifierItem tray backend.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use zbus::export::futures_core::Stream;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};

pub const WATCHER_BUS_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";
pub const HOST_BUS_NAME: &str = "org.kde.StatusNotifierHost-bwliss";
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";

/// Maximum number of tray items kept in the snapshot.
pub const MAX_TRAY_ITEMS: usize = 32;
/// Maximum source width or height accepted for an SNI icon pixmap.
pub const MAX_PIXMAP_DIMENSION: u32 = 256;
/// Maximum decoded/raw icon payload processed for one icon selection.
pub const MAX_ICON_BYTES: usize = 4 * 1024 * 1024;
/// Smallest pixmap size preferred when selecting an icon near 32px.
pub const PREFERRED_MIN_PIXMAP_SIZE: u32 = 24;

const EVENT_QUEUE_CAPACITY: usize = 64;
const ITEM_CALL_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_REGISTRATION_LEN: usize = 512;
const MAX_SERVICE_LEN: usize = 255;
const MAX_PATH_LEN: usize = 255;
const MAX_TEXT_BYTES: usize = 1024;
const MAX_ICON_NAME_BYTES: usize = 512;
const MAX_THEME_PATH_BYTES: usize = 1024;
const MAX_PIXMAP_CANDIDATES: usize = 64;
const MAX_MENU_DEPTH: usize = 8;
const MAX_MENU_ENTRIES: usize = 256;
const MAX_MENU_LABEL_BYTES: usize = 512;
pub const DBUS_MENU_INTERFACE: &str = "com.canonical.dbusmenu";

mod menu;
mod model;
mod service;
mod watcher;

pub use menu::*;
pub use model::*;
pub use service::*;
pub use watcher::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_pixmap(width: i32, height: i32, argb: [u8; 4]) -> (i32, i32, Vec<u8>) {
        let count = (width.max(0) as usize) * (height.max(0) as usize);
        let mut data = Vec::with_capacity(count * 4);
        for _ in 0..count {
            data.extend_from_slice(&argb);
        }
        (width, height, data)
    }

    #[test]
    fn parses_registration_variants() {
        let unique = parse_registration(":1.100/StatusNotifierItem").unwrap();
        assert_eq!(unique.service, ":1.100");
        assert_eq!(unique.path, "/StatusNotifierItem");
        assert_eq!(unique.normalized(), ":1.100/StatusNotifierItem");
        assert_eq!(unique.key(), ":1.100/StatusNotifierItem");

        let well_known = parse_registration("org.kde.StatusNotifierItem-1-1").unwrap();
        assert_eq!(well_known.service, "org.kde.StatusNotifierItem-1-1");
        assert_eq!(well_known.path, DEFAULT_ITEM_PATH);
        assert_eq!(
            well_known.normalized(),
            "org.kde.StatusNotifierItem-1-1/StatusNotifierItem"
        );

        let service_only = parse_registration(":1.42").unwrap();
        assert_eq!(service_only.service, ":1.42");
        assert_eq!(service_only.path, DEFAULT_ITEM_PATH);

        let custom_path = parse_registration("org.example.App/Tray/Icon").unwrap();
        assert_eq!(custom_path.service, "org.example.App");
        assert_eq!(custom_path.path, "/Tray/Icon");
        assert_eq!(custom_path.normalized(), "org.example.App/Tray/Icon");
    }

    #[test]
    fn rejects_invalid_registrations_without_panicking() {
        let bad_inputs = [
            "",
            " ",
            "/StatusNotifierItem",
            ":1.1//bad",
            ":1.1/foo/",
            ":1.1/bad-name",
            "bad service",
            "bad",
            "org..bad",
            ":1.1/foo bar",
            ":1.1/\0",
        ];
        for input in bad_inputs {
            assert!(
                parse_registration(input).is_none(),
                "expected invalid: {input:?}"
            );
        }
        let oversized = format!(":1.1/{}", "a".repeat(MAX_REGISTRATION_LEN + 1));
        assert!(parse_registration(&oversized).is_none());
    }

    #[test]
    fn decodes_argb32_big_endian_to_premultiplied_rgba() {
        // Pixel 1: A=0x80 R=0xff G=0x00 B=0x80
        // Pixel 2: A=0xff R=0x0a G=0x14 B=0x1e
        let data = [0x80, 0xff, 0x00, 0x80, 0xff, 0x0a, 0x14, 0x1e];
        let pixmap = decode_argb32(2, 1, &data).unwrap();
        assert_eq!(pixmap.width, 2);
        assert_eq!(pixmap.height, 1);
        assert_eq!(&pixmap.premultiplied_rgba[0..4], &[128, 0, 64, 128]);
        assert_eq!(&pixmap.premultiplied_rgba[4..8], &[10, 20, 30, 255]);

        let transparent = decode_argb32(1, 1, &[0x00, 0xff, 0xff, 0xff]).unwrap();
        assert_eq!(transparent.premultiplied_rgba, vec![0, 0, 0, 0]);
    }

    #[test]
    fn rejects_invalid_and_oversized_pixmaps() {
        assert!(decode_argb32(0, 1, &[]).is_none());
        assert!(decode_argb32(1, 0, &[]).is_none());
        assert!(decode_argb32(-1, 1, &[0, 0, 0, 0]).is_none());
        assert!(decode_argb32(1, -1, &[0, 0, 0, 0]).is_none());
        assert!(decode_argb32(1, 1, &[0, 0, 0]).is_none());
        assert!(decode_argb32(1, 1, &[0, 0, 0, 0, 0]).is_none());
        assert!(decode_argb32(i32::MAX, i32::MAX, &[]).is_none());
        assert!(decode_argb32(257, 1, &vec![0; 257 * 4]).is_none());
        let huge = vec![0u8; MAX_ICON_BYTES + 4];
        assert!(decode_argb32(1, 1, &huge).is_none());
    }

    #[test]
    fn selects_best_pixmap_deterministically() {
        let pixmaps = vec![
            solid_pixmap(16, 16, [0xff, 1, 1, 1]),
            solid_pixmap(32, 32, [0xff, 2, 2, 2]),
            solid_pixmap(24, 24, [0xff, 3, 3, 3]),
            solid_pixmap(64, 64, [0xff, 4, 4, 4]),
        ];
        let best = select_best_pixmap(&pixmaps).unwrap();
        assert_eq!((best.width, best.height), (24, 24));
        assert_eq!(best.premultiplied_rgba[0], 3);

        let small = vec![
            solid_pixmap(8, 8, [0xff, 5, 5, 5]),
            solid_pixmap(16, 16, [0xff, 6, 6, 6]),
            solid_pixmap(22, 22, [0xff, 7, 7, 7]),
        ];
        assert_eq!(select_best_pixmap(&small).unwrap().width, 22);

        let invalid = vec![
            (0, 0, Vec::new()),
            (24, 24, vec![0; 3]),
            (300, 300, vec![0; 300 * 300 * 4]),
            (-24, 24, Vec::new()),
        ];
        assert!(select_best_pixmap(&invalid).is_none());
        assert!(select_best_pixmap(&[]).is_none());
    }

    #[test]
    fn store_orders_dedups_updates_and_removes() {
        let mut store = TrayStore::new();
        assert_eq!(store.snapshot().generation, 0);
        assert!(store.items().is_empty());

        let a = parse_registration(":1.1/StatusNotifierItem").unwrap();
        let b = parse_registration("org.example.B").unwrap();
        let c = parse_registration(":1.2/Icon").unwrap();

        assert!(store.register(&a));
        assert!(store.register(&b));
        assert!(!store.register(&a));
        assert_eq!(
            store
                .items()
                .iter()
                .map(|item| item.key.clone())
                .collect::<Vec<_>>(),
            vec![a.key(), b.key()]
        );

        let mut updated = store.item(&a.key()).unwrap().clone();
        updated.title = "Alpha".to_owned();
        updated.id = "alpha".to_owned();
        let before = store.generation();
        assert!(store.update_item(updated.clone()));
        assert!(store.generation() > before);
        assert!(!store.update_item(updated));
        assert_eq!(store.items()[0].title, "Alpha");
        assert_eq!(store.items()[1].key, b.key());

        assert!(store.register(&c));
        assert!(store.unregister(&b.key()));
        assert!(!store.unregister(&b.key()));
        assert_eq!(
            store
                .items()
                .iter()
                .map(|item| item.key.clone())
                .collect::<Vec<_>>(),
            vec![a.key(), c.key()]
        );
    }

    #[test]
    fn store_removes_by_service_and_caps_items() {
        let mut store = TrayStore::new();
        let s1 = parse_registration(":1.2/StatusNotifierItem").unwrap();
        let s2 = parse_registration(":1.2/Other").unwrap();
        let s3 = parse_registration(":1.3/StatusNotifierItem").unwrap();
        assert!(store.register(&s1));
        assert!(store.register(&s2));
        assert!(store.register(&s3));
        let removed = store.remove_service(":1.2");
        assert_eq!(removed, vec![s1.key(), s2.key()]);
        assert_eq!(store.items().len(), 1);
        assert_eq!(store.items()[0].key, s3.key());
        assert!(store.remove_service(":1.2").is_empty());

        let mut capped = TrayStore::new();
        let mut accepted = 0;
        for index in 0..(MAX_TRAY_ITEMS + 8) {
            let registration = parse_registration(&format!(":1.{index}")).unwrap();
            if capped.register(&registration) {
                accepted += 1;
            }
        }
        assert_eq!(accepted, MAX_TRAY_ITEMS);
        assert_eq!(capped.items().len(), MAX_TRAY_ITEMS);
    }

    #[test]
    fn store_deduplicates_host_and_error_changes() {
        let mut store = TrayStore::new();
        assert!(store.set_host_registered(true));
        assert!(!store.set_host_registered(true));
        let generation = store.generation();
        assert!(store.set_error(Some("boom".to_owned())));
        assert!(!store.set_error(Some("boom".to_owned())));
        assert_eq!(store.generation(), generation + 1);
        assert!(store.set_error(None));
        assert!(!store.set_error(None));
        assert_eq!(store.snapshot().error, None);
    }

    #[test]
    fn item_icon_helpers_and_text_bounds() {
        let registration = parse_registration(":1.9/StatusNotifierItem").unwrap();
        let mut item = TrayItem::placeholder(&registration);
        assert!(!item.has_pixmap_icon());
        assert_eq!(item.icon_pixel_size(), None);
        item.icon_pixmap = decode_argb32(1, 1, &[0xff, 0xff, 0x00, 0x00]);
        assert!(item.has_pixmap_icon());
        assert_eq!(item.icon_pixel_size(), Some(1));

        let long = "é".repeat(MAX_TEXT_BYTES);
        let bounded = bounded_text(&long, MAX_TEXT_BYTES - 1);
        assert!(bounded.len() <= MAX_TEXT_BYTES - 1);
        assert!(bounded.is_char_boundary(bounded.len()));
        assert_eq!(optional_text(Some("  ".to_owned()), 16), None);
        assert_eq!(
            optional_text(Some("  hi  ".to_owned()), 16),
            Some("hi".to_owned())
        );
    }
    fn test_prop(value: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(value).expect("owned value")
    }

    fn test_props(
        label: &'static str,
        extra: Vec<(&'static str, OwnedValue)>,
    ) -> Value<'static> {
        let mut map: HashMap<String, OwnedValue> = HashMap::new();
        map.insert("label".to_owned(), test_prop(Value::from(label)));
        for (key, value) in extra {
            map.insert(key.to_owned(), value);
        }
        Value::from(OwnedValue::from(map))
    }

    fn test_node(
        id: i32,
        props: Value<'static>,
        children: Vec<Value<'static>>,
    ) -> Value<'static> {
        let structure = zbus::zvariant::StructureBuilder::new()
            .add_field(id)
            .append_field(props)
            .append_field(Value::Array(zbus::zvariant::Array::from(children)))
            .build()
            .unwrap();
        Value::Structure(structure)
    }

    fn test_layout(roots: Vec<Value<'static>>) -> Value<'static> {
        let root_props = test_props("root", Vec::new());
        test_node(0, root_props, roots)
    }

    #[test]
    fn decodes_dbusmenu_layout_bounded_with_submenus_and_toggles() {
        let check = test_node(
            1,
            test_props(
                "_Mute",
                vec![
                    ("toggle-type", test_prop(Value::from("checkmark"))),
                    ("toggle-state", OwnedValue::from(1i32)),
                ],
            ),
            Vec::new(),
        );
        let child = test_node(3, test_props("_Child", Vec::new()), Vec::new());
        let submenu = test_node(2, test_props("More", Vec::new()), vec![child]);
        let separator = test_node(
            4,
            test_props(
                "",
                vec![("type", test_prop(Value::from("separator")))],
            ),
            Vec::new(),
        );
        let hidden = test_node(
            5,
            test_props("Hidden", vec![("visible", OwnedValue::from(false))]),
            Vec::new(),
        );
        let layout = test_layout(vec![check, submenu, separator, hidden]);
        let menu = decode_menu_layout(7, &layout).expect("valid layout");
        assert_eq!(menu.revision, 7);
        assert_eq!(menu.entries.len(), 4);
        assert_eq!(menu.entries[0].id, 1);
        assert_eq!(tray_menu_label(&menu.entries[0].label), "Mute");
        assert_eq!(menu.entries[0].toggle_type.as_deref(), Some("checkmark"));
        assert!(menu.entries[0].is_checked());
        assert_eq!(menu.entries[1].id, 2);
        assert!(menu.entries[1].has_children());
        assert_eq!(menu.entries[1].children[0].id, 3);
        assert!(menu.entries[2].separator);
        assert!(!menu.entries[3].visible);
        assert!(decode_menu_layout(1, &Value::from("nope")).is_none());
    }

    #[test]
    fn menu_parser_rejects_malformed_and_enforces_entry_budget() {
        let bad = zbus::zvariant::StructureBuilder::new()
            .add_field("not-an-id")
            .append_field(test_props("Bad", Vec::new()))
            .append_field(Value::Array(zbus::zvariant::Array::from(Vec::<Value<'static>>::new())))
            .build()
            .unwrap();
        let layout = test_layout(vec![Value::Structure(bad)]);
        let menu = decode_menu_layout(1, &layout).unwrap();
        assert!(menu.entries.is_empty());

        let mut children = Vec::new();
        for id in 0..(MAX_MENU_ENTRIES + 32) {
            children.push(test_node(
                id as i32,
                test_props("Row", Vec::new()),
                Vec::new(),
            ));
        }
        let layout = test_layout(children);
        let menu = decode_menu_layout(1, &layout).unwrap();
        assert_eq!(menu.entries.len(), MAX_MENU_ENTRIES);
    }

    #[test]
    fn menu_label_strips_mnemonics_and_keeps_double_underscore() {
        assert_eq!(tray_menu_label("_Open"), "Open");
        assert_eq!(tray_menu_label("A__B_c"), "A_Bc");
        assert_eq!(tray_menu_label("No underscores"), "No underscores");
    }

    #[test]
    fn tray_names_details_and_order_follow_lucid_rules() {
        let mut a = TrayItem::placeholder(&parse_registration(":1.1/StatusNotifierItem").unwrap());
        a.title = "zeta".to_owned();
        a.id = "zeta".to_owned();
        a.status = "Passive".to_owned();
        let mut b = TrayItem::placeholder(&parse_registration(":1.2/StatusNotifierItem").unwrap());
        b.title = "alpha".to_owned();
        b.id = "alpha".to_owned();
        b.status = "NeedsAttention".to_owned();
        b.attention = true;
        b.needs_attention = true;
        let mut c = TrayItem::placeholder(&parse_registration(":1.3/StatusNotifierItem").unwrap());
        c.title = "beta".to_owned();
        c.id = "beta".to_owned();
        c.status = "Active".to_owned();
        c.tooltip_body = Some("<b>Playing</b> &amp; paused".to_owned());
        let mut electron =
            TrayItem::placeholder(&parse_registration(":1.4/StatusNotifierItem").unwrap());
        electron.id = "chrome_status_icon_1".to_owned();
        electron.title = "ignored".to_owned();
        electron.tooltip_title = Some("Signal".to_owned());
        assert_eq!(tray_item_name(&a), "Zeta");
        assert_eq!(tray_item_name(&electron), "Signal");
        assert_eq!(tray_item_detail(&c), "Playing & paused");
        assert_eq!(tray_item_detail(&electron), "");
        assert_eq!(
            tray_icon_source("spotify?path=/usr/share/icons/hicolor"),
            "/usr/share/icons/hicolor/spotify"
        );
        assert_eq!(tray_icon_source("utilities-terminal"), "utilities-terminal");
        assert!(tray_item_wants_attention(&b));
        let pixmap = decode_argb32(1, 1, &[0xff, 1, 2, 3]).unwrap();
        b.icon_pixmap = Some(TrayPixmap {
            width: 1,
            height: 1,
            premultiplied_rgba: vec![0, 0, 0, 0],
        });
        b.attention_icon_pixmap = Some(pixmap.clone());
        assert_eq!(b.display_icon_pixmap(), Some(&pixmap));
        b.attention = false;
        assert_eq!(b.display_icon_pixmap(), b.icon_pixmap.as_ref());
        // Same rank sorts by lowercase name; attention sorts first, passive last.
        assert_eq!(
            ordered_tray_items(&[a, b, c])
                .into_iter()
                .map(tray_item_name)
                .collect::<Vec<_>>(),
            vec!["Alpha", "Beta", "Zeta"]
        );
    }

    #[test]
    fn store_updates_menu_in_place_and_reports_changes() {
        let mut store = TrayStore::new();
        let reg = parse_registration(":1.5/StatusNotifierItem").unwrap();
        assert!(store.register(&reg));
        let menu = TrayMenu {
            revision: 1,
            entries: vec![TrayMenuEntry {
                id: 1,
                label: "_Open".to_owned(),
                enabled: true,
                visible: true,
                icon_name: None,
                icon_pixmap: None,
                toggle_type: None,
                toggle_state: 0,
                separator: false,
                children: Vec::new(),
            }],
        };
        let before = store.generation();
        assert!(store.update_menu(&reg.key(), Some(menu.clone())));
        assert!(store.generation() > before);
        assert!(!store.update_menu(&reg.key(), Some(menu.clone())));
        assert_eq!(store.item(&reg.key()).unwrap().menu, Some(menu.clone()));
        assert!(store.update_menu(&reg.key(), None));
        assert_eq!(store.item(&reg.key()).unwrap().menu, None);
        assert!(!store.update_menu("missing", None));
    }

}
