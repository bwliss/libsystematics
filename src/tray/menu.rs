// SPDX-License-Identifier: MIT
//! DBusMenu layout parsing and decoding.

use super::*;

pub fn unwrap_menu_variant<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

pub fn menu_i32(value: &Value<'_>) -> Option<i32> {
    match unwrap_menu_variant(value) {
        Value::I32(v) => Some(*v),
        Value::I16(v) => Some(i32::from(*v)),
        Value::I64(v) => i32::try_from(*v).ok(),
        Value::U32(v) => i32::try_from(*v).ok(),
        _ => None,
    }
}

pub fn menu_string(value: &Value<'_>) -> Option<String> {
    match unwrap_menu_variant(value) {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

pub fn menu_bool(value: &Value<'_>) -> Option<bool> {
    match unwrap_menu_variant(value) {
        Value::Bool(value) => Some(*value),
        _ => None,
    }
}

pub fn parse_menu_pixmap(value: &Value<'_>) -> Option<TrayPixmap> {
    let value = unwrap_menu_variant(value);
    let Value::Structure(structure) = value else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() != 3 {
        return None;
    }
    let width = menu_i32(&fields[0])?;
    let height = menu_i32(&fields[1])?;
    let Value::Array(data) = unwrap_menu_variant(&fields[2]) else {
        return None;
    };
    let mut bytes = Vec::with_capacity(data.len());
    for item in data.inner() {
        match item {
            Value::U8(byte) => bytes.push(*byte),
            _ => return None,
        }
    }
    decode_argb32(width, height, &bytes)
}

pub struct MenuParseBudget {
    pub remaining: usize,
}

pub fn parse_menu_entry(
    value: &Value<'_>,
    depth: usize,
    budget: &mut MenuParseBudget,
) -> Option<TrayMenuEntry> {
    if depth > MAX_MENU_DEPTH || budget.remaining == 0 {
        return None;
    }
    budget.remaining -= 1;
    let value = unwrap_menu_variant(value);
    let Value::Structure(structure) = value else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() < 3 {
        return None;
    }
    let id = menu_i32(&fields[0])?;
    let mut label = String::new();
    let mut enabled = true;
    let mut visible = true;
    let mut icon_name = None;
    let mut icon_pixmap = None;
    let mut toggle_type = None;
    let mut toggle_state = 0;
    let mut separator = false;

    if let Value::Dict(properties) = unwrap_menu_variant(&fields[1]) {
        for (key, val) in properties.iter() {
            let Some(key) = menu_string(key) else {
                continue;
            };
            let val = unwrap_menu_variant(val);
            match key.as_str() {
                "label" => {
                    if let Some(text) = menu_string(val) {
                        label = bounded_text(&text, MAX_MENU_LABEL_BYTES);
                    }
                }
                "enabled" => {
                    if let Some(value) = menu_bool(val) {
                        enabled = value;
                    }
                }
                "visible" => {
                    if let Some(value) = menu_bool(val) {
                        visible = value;
                    }
                }
                "type" => {
                    if let Some(text) = menu_string(val) {
                        separator = text == "separator";
                    }
                }
                "toggle-type" => {
                    if let Some(text) = menu_string(val) {
                        let text = text.trim();
                        if !text.is_empty() {
                            toggle_type = Some(bounded_text(text, 32));
                        }
                    }
                }
                "toggle-state" => {
                    if let Some(state) = menu_i32(val) {
                        toggle_state = state;
                    }
                }
                "icon-name" => {
                    icon_name = optional_text(menu_string(val), MAX_ICON_NAME_BYTES);
                }
                "icon-data" => {
                    icon_pixmap = parse_menu_pixmap(val);
                }
                _ => {}
            }
        }
    }

    let mut children = Vec::new();
    if let Value::Array(array) = unwrap_menu_variant(&fields[2]) {
        for child in array.inner() {
            if budget.remaining == 0 {
                break;
            }
            if let Some(entry) = parse_menu_entry(child, depth + 1, budget) {
                children.push(entry);
            }
        }
    }

    Some(TrayMenuEntry {
        id,
        label,
        enabled,
        visible,
        icon_name,
        icon_pixmap,
        toggle_type,
        toggle_state,
        separator,
        children,
    })
}

/// Decode a DBusMenu `GetLayout` reply value `(ia{sv}av)` into a menu tree.
/// Bounded in depth and total entries; malformed nodes are skipped.
pub fn decode_menu_layout(revision: u32, value: &Value<'_>) -> Option<TrayMenu> {
    let value = unwrap_menu_variant(value);
    let Value::Structure(root) = value else {
        return None;
    };
    let fields = root.fields();
    if fields.len() < 3 {
        return None;
    }
    let Value::Array(children) = unwrap_menu_variant(&fields[2]) else {
        return None;
    };
    let mut budget = MenuParseBudget {
        remaining: MAX_MENU_ENTRIES,
    };
    let mut entries = Vec::new();
    for child in children.inner() {
        if budget.remaining == 0 {
            break;
        }
        if let Some(entry) = parse_menu_entry(child, 1, &mut budget) {
            entries.push(entry);
        }
    }
    Some(TrayMenu {
        revision,
        entries,
    })
}

pub async fn build_menu_proxy<'a>(
    conn: &zbus::Connection,
    service: &'a str,
    path: &'a str,
) -> Result<zbus::Proxy<'a>, String> {
    let builder = zbus::proxy::Builder::new(conn)
        .destination(service)
        .map_err(|error| error.to_string())?
        .path(path)
        .map_err(|error| error.to_string())?
        .interface(DBUS_MENU_INTERFACE)
        .map_err(|error| error.to_string())?
        .cache_properties(CacheProperties::No);
    builder.build().await.map_err(|error| error.to_string())
}

pub async fn fetch_menu_layout(proxy: &zbus::Proxy<'_>) -> Result<TrayMenu, String> {
    let reply = proxy
        .call_method("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
        .await
        .map_err(|error| error.to_string())?;
    let reply_body = reply.body();
    let body: Structure<'_> = reply_body
        .deserialize()
        .map_err(|error| error.to_string())?;
    let fields = body.fields();
    if fields.len() != 2 {
        return Err("invalid DBusMenu GetLayout reply".to_owned());
    }
    let revision = match &fields[0] {
        Value::U32(revision) => *revision,
        _ => return Err("invalid DBusMenu GetLayout revision".to_owned()),
    };
    decode_menu_layout(revision, &fields[1])
        .ok_or_else(|| "invalid DBusMenu GetLayout layout".to_owned())
}

pub async fn run_menu_task(
    conn: zbus::Connection,
    service: String,
    menu_path: String,
    key: String,
    token: u64,
    events: AsyncSender<RuntimeMessage>,
) {
    let proxy = match build_menu_proxy(&conn, &service, &menu_path).await {
        Ok(proxy) => proxy,
        Err(_) => return,
    };
    let mut signals = match proxy.receive_all_signals().await {
        Ok(signals) => signals,
        Err(_) => return,
    };
    if let Ok(menu) = fetch_menu_layout(&proxy).await {
        if !events.send(RuntimeMessage::MenuUpdated { key: key.clone(), token, menu }) {
            return;
        }
    }
    while let Some(message) = next_stream(&mut signals).await {
        let member = message
            .header()
            .member()
            .map(|member| member.as_str().to_owned());
        match member.as_deref() {
            Some("LayoutUpdated" | "ItemsPropertiesUpdated" | "ItemActivationRequested") => {
                if let Ok(menu) = fetch_menu_layout(&proxy).await {
                    if !events.send(RuntimeMessage::MenuUpdated {
                        key: key.clone(),
                        token,
                        menu,
                    }) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}

pub async fn handle_menu_event(
    conn: zbus::Connection,
    service: String,
    menu_path: String,
    key: String,
    token: u64,
    events: AsyncSender<RuntimeMessage>,
    action: TrayAction,
) {
    let Ok(proxy) = build_menu_proxy(&conn, &service, &menu_path).await else {
        return;
    };
    let timestamp = unix_timestamp_u32();
    let data = OwnedValue::from(0i32);
    match action {
        TrayAction::MenuAboutToShow => {
            let _ = proxy
                .call::<_, _, ()>(
                    "Event",
                    &(0i32, "about-to-show", &data, timestamp),
                )
                .await;
        }
        TrayAction::MenuActivate { id } => {
            let _ = proxy
                .call::<_, _, ()>("Event", &(id, "clicked", &data, timestamp))
                .await;
        }
        _ => return,
    }
    if let Ok(menu) = fetch_menu_layout(&proxy).await {
        let _ = events.send(RuntimeMessage::MenuUpdated { key, token, menu });
    }
}
