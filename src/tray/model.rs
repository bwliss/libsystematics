// SPDX-License-Identifier: MIT
//! Tray registration, pixmap, menu, item, ordering and text helpers.

use super::*;

/// A normalized StatusNotifierItem registration: a D-Bus service name plus
/// the object path of its `org.kde.StatusNotifierItem` interface.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrayRegistration {
    pub service: String,
    pub path: String,
}

impl TrayRegistration {
    /// Parse a watcher registration string.
    ///
    /// Accepts `:1.100/StatusNotifierItem`, `:1.100` (default path),
    /// `org.kde.StatusNotifierItem-1-1` (default path) and arbitrary valid
    /// `service/path` combinations. Invalid or oversized strings return `None`.
    pub fn parse(input: &str) -> Option<Self> {
        if input.is_empty() || input.len() > MAX_REGISTRATION_LEN {
            return None;
        }
        if input
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            return None;
        }
        match input.find('/') {
            Some(index) => {
                let (service, path) = input.split_at(index);
                if !is_valid_service_name(service) || !is_valid_object_path(path) {
                    return None;
                }
                Some(Self {
                    service: service.to_owned(),
                    path: path.to_owned(),
                })
            }
            None => {
                if !is_valid_service_name(input) {
                    return None;
                }
                Some(Self {
                    service: input.to_owned(),
                    path: DEFAULT_ITEM_PATH.to_owned(),
                })
            }
        }
    }

    /// Canonical watcher registration string (`service + path`).
    pub fn normalized(&self) -> String {
        format!("{}{}", self.service, self.path)
    }

    /// Stable item key. Because D-Bus bus names cannot contain `/`, the
    /// normalized registration string is already unique.
    pub fn key(&self) -> String {
        self.normalized()
    }
}

/// Parse a watcher registration string. See [`TrayRegistration::parse`].
pub fn parse_registration(input: &str) -> Option<TrayRegistration> {
    TrayRegistration::parse(input)
}

pub fn is_valid_service_name(service: &str) -> bool {
    if service.is_empty() || service.len() > MAX_SERVICE_LEN {
        return false;
    }
    zbus::names::BusName::try_from(service).is_ok()
}

pub fn is_valid_object_path(path: &str) -> bool {
    if path.is_empty() || path.len() > MAX_PATH_LEN || !path.starts_with('/') {
        return false;
    }
    zbus::zvariant::ObjectPath::try_from(path).is_ok()
}

/// A decoded StatusNotifierItem icon pixmap in premultiplied RGBA8 sRGB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPixmap {
    pub width: u32,
    pub height: u32,
    /// Row-major, 4 bytes per pixel, premultiplied RGBA8.
    pub premultiplied_rgba: Vec<u8>,
}

/// One entry of a com.canonical.dbusmenu menu tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayMenuEntry {
    /// DBusMenu numeric id used for `Event` calls.
    pub id: i32,
    /// Raw menu label (may still contain mnemonic underscores).
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub icon_name: Option<String>,
    pub icon_pixmap: Option<TrayPixmap>,
    /// `"checkmark"` or `"radio"` when the entry is toggleable.
    pub toggle_type: Option<String>,
    /// DBusMenu toggle-state integer: 0 off, 1 on, 2 indeterminate.
    pub toggle_state: i32,
    pub separator: bool,
    pub children: Vec<TrayMenuEntry>,
}

impl TrayMenuEntry {
    pub fn has_children(&self) -> bool {
        !self.children.is_empty()
    }

    pub fn is_checked(&self) -> bool {
        self.toggle_type.is_some() && self.toggle_state != 0
    }
}

/// A fetched DBusMenu layout for one tray item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayMenu {
    pub revision: u32,
    pub entries: Vec<TrayMenuEntry>,
}

/// One tray item exposed to the parent shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayItem {
    /// Stable key, equal to `service + path`.
    pub key: String,
    pub service: String,
    pub path: String,
    pub id: String,
    pub title: String,
    /// Raw SNI status (`Passive`, `Active` or `NeedsAttention`).
    pub status: String,
    pub category: String,
    pub icon_name: Option<String>,
    pub icon_theme_path: Option<PathBuf>,
    pub icon_pixmap: Option<TrayPixmap>,
    /// True when `status == "NeedsAttention"`.
    pub attention: bool,
    /// Alias of [`TrayItem::attention`] for callers that use SNI wording.
    pub needs_attention: bool,
    pub attention_icon_name: Option<String>,
    pub attention_icon_pixmap: Option<TrayPixmap>,
    pub overlay_icon_name: Option<String>,
    pub overlay_icon_pixmap: Option<TrayPixmap>,
    pub item_is_menu: bool,
    pub menu_path: Option<String>,
    pub tooltip_title: Option<String>,
    pub tooltip_body: Option<String>,
    /// Fetched com.canonical.dbusmenu layout, when the item exposes one.
    pub menu: Option<TrayMenu>,
}

impl TrayItem {
    pub fn placeholder(registration: &TrayRegistration) -> Self {
        Self {
            key: registration.key(),
            service: registration.service.clone(),
            path: registration.path.clone(),
            id: String::new(),
            title: String::new(),
            status: "Passive".to_owned(),
            category: "ApplicationStatus".to_owned(),
            icon_name: None,
            icon_theme_path: None,
            icon_pixmap: None,
            attention: false,
            needs_attention: false,
            attention_icon_name: None,
            attention_icon_pixmap: None,
            overlay_icon_name: None,
            overlay_icon_pixmap: None,
            item_is_menu: false,
            menu_path: None,
            tooltip_title: None,
            tooltip_body: None,
            menu: None,
        }
    }

    /// Chosen pixmap edge length in physical pixels, if a pixmap is present.
    pub fn icon_pixel_size(&self) -> Option<u32> {
        self.icon_pixmap
            .as_ref()
            .map(|pixmap| pixmap.width.max(pixmap.height))
    }

    /// Parent shells should raster `icon_pixmap` when present, otherwise
    /// resolve `icon_name` through the existing icon cache, optionally using
    /// `icon_theme_path` as an extra search root.
    pub fn has_pixmap_icon(&self) -> bool {
        self.icon_pixmap.is_some()
    }

    /// True when the item advertises a DBusMenu object path.
    pub fn has_menu(&self) -> bool {
        self.menu_path.is_some()
    }

    /// An item whose primary click should open its menu rather than activate.
    pub fn only_menu(&self) -> bool {
        self.item_is_menu && self.has_menu()
    }

    /// The icon pixmap to paint for the current status: attention icon while
    /// the item needs attention, otherwise the regular icon.
    pub fn display_icon_pixmap(&self) -> Option<&TrayPixmap> {
        if self.attention {
            self.attention_icon_pixmap
                .as_ref()
                .or(self.icon_pixmap.as_ref())
        } else {
            self.icon_pixmap.as_ref()
        }
    }

    /// The icon name to resolve for the current status.
    pub fn display_icon_name(&self) -> Option<&str> {
        if self.attention {
            self.attention_icon_name
                .as_deref()
                .or(self.icon_name.as_deref())
        } else {
            self.icon_name.as_deref()
        }
    }
}

/// Resolve Lucid `Tray.iconSource`: `name?path=dir` names a file in `dir`.
pub fn tray_icon_source(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let Some(index) = raw.find("?path=") else {
        return raw.to_owned();
    };
    let name = &raw[..index];
    let dir = &raw[index + 6..];
    let file = name.rsplit('/').next().unwrap_or(name);
    if dir.is_empty() || file.is_empty() {
        return raw.to_owned();
    }
    format!("{}/{}", dir.trim_end_matches('/'), file)
}

/// Clean a DBusMenu label's mnemonic underscores (`__` is one literal `_`).
pub fn tray_menu_label(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if chars.peek() == Some(&'_') {
                chars.next();
                out.push('_');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Convert tooltip markup to one bounded plain-text line.
pub fn tray_plain_text(text: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            '&' => {
                let mut entity = String::new();
                while let Some(&next) = chars.peek() {
                    if next == ';' || entity.len() >= 10 || next.is_whitespace() {
                        break;
                    }
                    entity.push(next);
                    chars.next();
                }
                if chars.peek() == Some(&';') {
                    chars.next();
                    let replacement = match entity.as_str() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" | "#39" => Some('\''),
                        "nbsp" => Some(' '),
                        _ => None,
                    };
                    if let Some(replacement) = replacement {
                        out.push(replacement);
                    } else {
                        out.push('&');
                        out.push_str(&entity);
                        out.push(';');
                    }
                } else {
                    out.push('&');
                    out.push_str(&entity);
                }
            }
            ch if ch.is_whitespace() => out.push(' '),
            ch if !ch.is_control() => out.push(ch),
            _ => {}
        }
    }
    let trimmed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    bounded_text(trimmed.trim(), max_bytes)
}

pub fn is_electron_item(item: &TrayItem) -> bool {
    item.id.starts_with("chrome_status_icon")
}

/// Friendly tray app name following Lucid `Tray.nameOf`.
pub fn tray_item_name(item: &TrayItem) -> String {
    let electron = is_electron_item(item);
    let first = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let raw = if electron {
        first(item.tooltip_title.as_deref())
            .or_else(|| first(Some(item.title.as_str())))
            .or_else(|| first(Some(item.id.as_str())))
    } else {
        first(Some(item.title.as_str()))
            .or_else(|| first(item.tooltip_title.as_deref()))
            .or_else(|| first(Some(item.id.as_str())))
    }
    .or_else(|| first(Some(item.service.as_str())))
    .unwrap_or_else(|| "Unknown".to_owned());
    let raw = bounded_text(&raw, MAX_MENU_LABEL_BYTES);
    if raw.chars().any(char::is_uppercase) {
        raw
    } else {
        let mut chars = raw.chars();
        match chars.next() {
            Some(first) if first.is_alphabetic() => {
                let mut out = first.to_uppercase().collect::<String>();
                out.push_str(chars.as_str());
                out
            }
            _ => raw,
        }
    }
}

/// One line of status under the app name, or the empty string.
pub fn tray_item_detail(item: &TrayItem) -> String {
    if let Some(body) = item.tooltip_body.as_deref() {
        let body = tray_plain_text(body, MAX_TEXT_BYTES);
        if !body.is_empty() {
            return body;
        }
    }
    if let Some(title) = item.tooltip_title.as_deref() {
        let title = tray_plain_text(title, MAX_TEXT_BYTES);
        if !title.is_empty()
            && !is_electron_item(item)
            && title.to_lowercase() != tray_item_name(item).to_lowercase()
        {
            return title;
        }
    }
    String::new()
}

pub fn tray_item_wants_attention(item: &TrayItem) -> bool {
    item.attention || item.status == "NeedsAttention"
}

pub fn tray_rank(item: &TrayItem) -> u8 {
    if tray_item_wants_attention(item) {
        0
    } else if item.status == "Passive" {
        2
    } else {
        1
    }
}

/// Apps the tray shows, ordered attention-first, active, idle, then by name.
pub fn ordered_tray_items(items: &[TrayItem]) -> Vec<&TrayItem> {
    let mut ordered: Vec<&TrayItem> = items.iter().collect();
    ordered.sort_by(|a, b| {
        let rank = tray_rank(a).cmp(&tray_rank(b));
        if rank != std::cmp::Ordering::Equal {
            rank
        } else {
            tray_item_name(a)
                .to_lowercase()
                .cmp(&tray_item_name(b).to_lowercase())
        }
    });
    ordered
}

/// Immutable tray state published to the UI thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraySnapshot {
    pub items: Vec<TrayItem>,
    pub host_registered: bool,
    pub error: Option<String>,
    pub generation: u64,
}

/// Bounded notifications posted by [`TrayService`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Snapshot(Arc<TraySnapshot>),
    Error(String),
}

/// Pure in-memory tray model. Runtime code and tests apply watcher/item
/// updates through this type without touching D-Bus.
#[derive(Clone, Debug, Default)]
pub struct TrayStore {
    pub items: Vec<TrayItem>,
    pub host_registered: bool,
    pub error: Option<String>,
    pub generation: u64,
}

impl TrayStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> TraySnapshot {
        TraySnapshot {
            items: self.items.clone(),
            host_registered: self.host_registered,
            error: self.error.clone(),
            generation: self.generation,
        }
    }

    pub fn items(&self) -> &[TrayItem] {
        &self.items
    }

    pub fn item(&self, key: &str) -> Option<&TrayItem> {
        self.items.iter().find(|item| item.key == key)
    }

    pub fn host_registered(&self) -> bool {
        self.host_registered
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Add a placeholder item for a new registration. Duplicate keys and
    /// registrations beyond [`MAX_TRAY_ITEMS`] are rejected.
    pub fn register(&mut self, registration: &TrayRegistration) -> bool {
        let key = registration.key();
        if self.items.iter().any(|item| item.key == key) {
            return false;
        }
        if self.items.len() >= MAX_TRAY_ITEMS {
            return false;
        }
        self.items.push(TrayItem::placeholder(registration));
        self.bump();
        true
    }

    /// Remove an item by key, preserving the order of all remaining items.
    pub fn unregister(&mut self, key: &str) -> bool {
        let Some(index) = self.items.iter().position(|item| item.key == key) else {
            return false;
        };
        self.items.remove(index);
        self.bump();
        true
    }

    /// Remove every item belonging to `service`, preserving the relative order
    /// of the survivors. Returns the removed keys in their previous order.
    pub fn remove_service(&mut self, service: &str) -> Vec<String> {
        let mut removed = Vec::new();
        let mut index = 0;
        while index < self.items.len() {
            if self.items[index].service == service {
                removed.push(self.items.remove(index).key);
            } else {
                index += 1;
            }
        }
        if !removed.is_empty() {
            self.bump();
        }
        removed
    }

    /// Replace an existing item in place, or append it if unknown and under
    /// the item cap. Returns whether the snapshot actually changed.
    pub fn update_item(&mut self, item: TrayItem) -> bool {
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|existing| existing.key == item.key)
        {
            if *existing == item {
                return false;
            }
            *existing = item;
            self.bump();
            true
        } else if self.items.len() < MAX_TRAY_ITEMS {
            self.items.push(item);
            self.bump();
            true
        } else {
            false
        }
    }

    /// Replace the fetched DBusMenu layout for an item.
    pub fn update_menu(&mut self, key: &str, menu: Option<TrayMenu>) -> bool {
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else {
            return false;
        };
        if item.menu == menu {
            return false;
        }
        item.menu = menu;
        self.bump();
        true
    }

    pub fn set_host_registered(&mut self, registered: bool) -> bool {
        if self.host_registered == registered {
            return false;
        }
        self.host_registered = registered;
        self.bump();
        true
    }

    pub fn set_error(&mut self, error: Option<String>) -> bool {
        if self.error == error {
            return false;
        }
        self.error = error;
        self.bump();
        true
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Decode an SNI `(iiay)` icon pixmap.
///
/// Input pixels are ARGB32 in big-endian/network byte order (`A R G B`).
/// Output is premultiplied RGBA8. Zero/negative/oversized dimensions,
/// mismatched byte lengths, overflow and payloads over [`MAX_ICON_BYTES`] are
/// rejected without panicking.
pub fn decode_argb32(width: i32, height: i32, data: &[u8]) -> Option<TrayPixmap> {
    let (width, height, expected) = validate_pixmap_dimensions(width, height)?;
    if data.len() != expected {
        return None;
    }
    let mut premultiplied_rgba = Vec::with_capacity(expected);
    for pixel in data.chunks_exact(4) {
        let alpha = pixel[0];
        premultiplied_rgba.push(premultiply_channel(pixel[1], alpha));
        premultiplied_rgba.push(premultiply_channel(pixel[2], alpha));
        premultiplied_rgba.push(premultiply_channel(pixel[3], alpha));
        premultiplied_rgba.push(alpha);
    }
    Some(TrayPixmap {
        width,
        height,
        premultiplied_rgba,
    })
}

pub fn validate_pixmap_dimensions(width: i32, height: i32) -> Option<(u32, u32, usize)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let width = width as u32;
    let height = height as u32;
    if width > MAX_PIXMAP_DIMENSION || height > MAX_PIXMAP_DIMENSION {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    let bytes = pixels.checked_mul(4)?;
    if bytes == 0 || bytes > MAX_ICON_BYTES {
        return None;
    }
    Some((width, height, bytes))
}

pub fn premultiply_channel(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

/// Choose and decode the most suitable pixmap from an SNI `IconPixmap` array.
///
/// Sizes are measured as `max(width, height)`. Pixmaps at least
/// [`PREFERRED_MIN_PIXMAP_SIZE`] (24px) are preferred, choosing the smallest
/// such size; if none reaches 24px, the largest smaller pixmap is used. Ties
/// keep the first candidate. Invalid/oversized candidates are skipped.
pub fn select_best_pixmap(pixmaps: &[(i32, i32, Vec<u8>)]) -> Option<TrayPixmap> {
    let mut best: Option<(u8, u32, usize)> = None;
    let mut total_raw_bytes = 0usize;

    for (index, (width, height, data)) in pixmaps.iter().enumerate().take(MAX_PIXMAP_CANDIDATES) {
        let Some((width, height, expected)) = validate_pixmap_dimensions(*width, *height) else {
            continue;
        };
        if data.len() != expected || data.len() > MAX_ICON_BYTES {
            continue;
        }
        total_raw_bytes = total_raw_bytes.saturating_add(data.len());
        if total_raw_bytes > MAX_ICON_BYTES {
            break;
        }

        let size = width.max(height);
        let (bucket, score) = if size >= PREFERRED_MIN_PIXMAP_SIZE {
            (0u8, size)
        } else {
            (1u8, u32::MAX - size)
        };
        let replace = match best {
            None => true,
            Some((best_bucket, best_score, _)) => (bucket, score) < (best_bucket, best_score),
        };
        if replace {
            best = Some((bucket, score, index));
        }
    }

    let (_, _, index) = best?;
    let (width, height, data) = &pixmaps[index];
    decode_argb32(*width, *height, data)
}

pub fn bounded_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

pub fn optional_text(value: Option<String>, max_bytes: usize) -> Option<String> {
    let value = value?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(bounded_text(trimmed, max_bytes))
    }
}
