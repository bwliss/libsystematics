// SPDX-License-Identifier: MIT
//! Background tray runtime, publisher, and public service handle.

use super::*;

// ---------------------------------------------------------------------------
// Background runtime
// ---------------------------------------------------------------------------

pub enum RuntimeMessage {
    Register(TrayRegistration),
    Unregister(TrayRegistration),
    HostRegistered,
    ItemUpdated {
        key: String,
        token: u64,
        item: TrayItem,
    },
    ItemFailed {
        key: String,
        token: u64,
        error: String,
    },
    ItemVanished {
        key: String,
        token: u64,
    },
    MenuUpdated {
        key: String,
        token: u64,
        menu: TrayMenu,
    },
    NameOwnerChanged {
        name: String,
        vanished: bool,
    },
    BackgroundError(String),
    Command(TrayCommand),
    Shutdown,
}

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    Activate { x: i32, y: i32 },
    SecondaryActivate { x: i32, y: i32 },
    ContextMenu { x: i32, y: i32 },
    Scroll { delta: i32, horizontal: bool },
    MenuAboutToShow,
    MenuActivate { id: i32 },
}

#[derive(Clone, Debug)]
pub struct TrayCommand {
    pub key: String,
    pub action: TrayAction,
}

pub struct Publisher {
    snapshot: Arc<Mutex<Arc<TraySnapshot>>>,
    event_tx: SyncSender<TrayEvent>,
    pending: Option<Arc<TraySnapshot>>,
    last_error: Option<String>,
}

impl Publisher {
    fn new(snapshot: Arc<Mutex<Arc<TraySnapshot>>>, event_tx: SyncSender<TrayEvent>) -> Self {
        Self {
            snapshot,
            event_tx,
            pending: None,
            last_error: None,
        }
    }

    fn publish(&mut self, store: &TrayStore) {
        let snapshot = Arc::new(store.snapshot());
        *lock_snapshot(&self.snapshot) = snapshot.clone();
        self.pending = Some(snapshot);
        self.flush_pending();
    }

    fn flush_pending(&mut self) {
        let Some(snapshot) = self.pending.clone() else {
            return;
        };
        match self.event_tx.try_send(TrayEvent::Snapshot(snapshot)) {
            Ok(()) => self.pending = None,
            Err(TrySendError::Full(_)) => {
                // Keep the newest snapshot queued for the next runtime wakeup.
                // `TrayService::snapshot()` always has the latest state already.
            }
            Err(TrySendError::Disconnected(_)) => self.pending = None,
        }
    }

    fn error(&mut self, store: &mut TrayStore, message: String) {
        if self.last_error.as_deref() == Some(message.as_str()) {
            return;
        }
        self.last_error = Some(message.clone());
        store.set_error(Some(message.clone()));
        let _ = self.event_tx.try_send(TrayEvent::Error(message));
        self.publish(store);
    }
}

pub fn lock_snapshot(snapshot: &Mutex<Arc<TraySnapshot>>) -> MutexGuard<'_, Arc<TraySnapshot>> {
    snapshot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub async fn next_stream<S>(stream: &mut S) -> Option<S::Item>
where
    S: Stream + Unpin,
{
    std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

pub async fn build_item_proxy<'a>(
    conn: &zbus::Connection,
    registration: &'a TrayRegistration,
) -> Result<zbus::Proxy<'a>, String> {
    let builder = zbus::proxy::Builder::new(conn)
        .destination(registration.service.as_str())
        .map_err(|error| error.to_string())?
        .path(registration.path.as_str())
        .map_err(|error| error.to_string())?
        .interface(ITEM_INTERFACE)
        .map_err(|error| error.to_string())?
        .cache_properties(CacheProperties::No);
    builder.build().await.map_err(|error| error.to_string())
}

pub async fn get_prop<T>(proxy: &zbus::Proxy<'_>, name: &str, any_success: &mut bool) -> Option<T>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
    <T as TryFrom<zbus::zvariant::OwnedValue>>::Error: Into<zbus::Error>,
{
    match proxy.get_property::<T>(name).await {
        Ok(value) => {
            *any_success = true;
            Some(value)
        }
        Err(_) => None,
    }
}

pub async fn fetch_item(
    proxy: &zbus::Proxy<'_>,
    registration: &TrayRegistration,
) -> Result<TrayItem, String> {
    let mut any_success = false;
    let id = get_prop::<String>(proxy, "Id", &mut any_success)
        .await
        .unwrap_or_default();
    let title = get_prop::<String>(proxy, "Title", &mut any_success)
        .await
        .unwrap_or_default();
    let status = get_prop::<String>(proxy, "Status", &mut any_success).await;
    let category = get_prop::<String>(proxy, "Category", &mut any_success).await;
    let icon_name = get_prop::<String>(proxy, "IconName", &mut any_success).await;
    let icon_theme_path = get_prop::<String>(proxy, "IconThemePath", &mut any_success).await;
    let raw_icon_pixmap =
        get_prop::<Vec<(i32, i32, Vec<u8>)>>(proxy, "IconPixmap", &mut any_success).await;
    let attention_icon_name =
        get_prop::<String>(proxy, "AttentionIconName", &mut any_success).await;
    let raw_attention_icon_pixmap =
        get_prop::<Vec<(i32, i32, Vec<u8>)>>(proxy, "AttentionIconPixmap", &mut any_success).await;
    let overlay_icon_name = get_prop::<String>(proxy, "OverlayIconName", &mut any_success).await;
    let raw_overlay_icon_pixmap =
        get_prop::<Vec<(i32, i32, Vec<u8>)>>(proxy, "OverlayIconPixmap", &mut any_success).await;
    let item_is_menu = get_prop::<bool>(proxy, "ItemIsMenu", &mut any_success)
        .await
        .unwrap_or(false);
    let menu = get_prop::<OwnedObjectPath>(proxy, "Menu", &mut any_success).await;
    let tooltip = get_prop::<(String, Vec<(i32, i32, Vec<u8>)>, String, String)>(
        proxy,
        "ToolTip",
        &mut any_success,
    )
    .await;

    if !any_success {
        return Err("no StatusNotifierItem properties could be read".to_owned());
    }

    let status = bounded_text(status.unwrap_or_default().trim(), MAX_TEXT_BYTES);
    let status = if status.is_empty() {
        "Passive".to_owned()
    } else {
        status
    };
    let needs_attention = status == "NeedsAttention";
    let category = bounded_text(category.unwrap_or_default().trim(), MAX_TEXT_BYTES);
    let category = if category.is_empty() {
        "ApplicationStatus".to_owned()
    } else {
        category
    };
    let icon_theme_path = icon_theme_path.and_then(|path| {
        let path = path.trim();
        if path.is_empty() || path.len() > MAX_THEME_PATH_BYTES {
            None
        } else {
            Some(PathBuf::from(bounded_text(path, MAX_THEME_PATH_BYTES)))
        }
    });
    let icon_pixmap = raw_icon_pixmap.as_deref().and_then(select_best_pixmap);
    let attention_icon_pixmap = raw_attention_icon_pixmap
        .as_deref()
        .and_then(select_best_pixmap);
    let overlay_icon_pixmap = raw_overlay_icon_pixmap
        .as_deref()
        .and_then(select_best_pixmap);
    let menu_path = menu.and_then(|path| {
        let path = path.as_str();
        if path.is_empty() || path == "/" {
            None
        } else {
            Some(bounded_text(path, MAX_PATH_LEN))
        }
    });
    let (tooltip_title, tooltip_body) = match tooltip {
        Some((_, _, title, body)) => (
            optional_text(Some(title), MAX_TEXT_BYTES),
            optional_text(Some(body), MAX_TEXT_BYTES),
        ),
        None => (None, None),
    };

    Ok(TrayItem {
        key: registration.key(),
        service: registration.service.clone(),
        path: registration.path.clone(),
        id: bounded_text(id.trim(), MAX_TEXT_BYTES),
        title: bounded_text(title.trim(), MAX_TEXT_BYTES),
        status,
        category,
        icon_name: optional_text(icon_name, MAX_ICON_NAME_BYTES),
        icon_theme_path,
        icon_pixmap,
        attention: needs_attention,
        needs_attention,
        attention_icon_name: optional_text(attention_icon_name, MAX_ICON_NAME_BYTES),
        attention_icon_pixmap,
        overlay_icon_name: optional_text(overlay_icon_name, MAX_ICON_NAME_BYTES),
        overlay_icon_pixmap,
        item_is_menu,
        menu_path,
        tooltip_title,
        tooltip_body,
        menu: None,
    })
}

pub fn unix_timestamp_u32() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as u32)
}

pub async fn run_item_task(
    conn: zbus::Connection,
    registration: TrayRegistration,
    token: u64,
    events: AsyncSender<RuntimeMessage>,
) {
    let key = registration.key();
    let proxy = match build_item_proxy(&conn, &registration).await {
        Ok(proxy) => proxy,
        Err(error) => {
            let _ = events.send(RuntimeMessage::ItemFailed { key, token, error });
            return;
        }
    };
    let mut signals = match proxy.receive_all_signals().await {
        Ok(signals) => signals,
        Err(error) => {
            let _ = events.send(RuntimeMessage::ItemFailed {
                key,
                token,
                error: error.to_string(),
            });
            return;
        }
    };
    match fetch_item(&proxy, &registration).await {
        Ok(item) => {
            let _ = events.send(RuntimeMessage::ItemUpdated {
                key: key.clone(),
                token,
                item,
            });
        }
        Err(error) => {
            let _ = events.send(RuntimeMessage::ItemFailed { key, token, error });
            return;
        }
    }

    while let Some(message) = next_stream(&mut signals).await {
        let member = message
            .header()
            .member()
            .map(|member| member.as_str().to_owned());
        match member.as_deref() {
            Some(
                "NewTitle" | "NewIcon" | "NewAttentionIcon" | "NewOverlayIcon" | "NewStatus"
                | "NewMenu" | "NewToolTip",
            ) => match fetch_item(&proxy, &registration).await {
                Ok(item) => {
                    let _ = events.send(RuntimeMessage::ItemUpdated {
                        key: key.clone(),
                        token,
                        item,
                    });
                }
                Err(error) => {
                    let _ = events.send(RuntimeMessage::ItemFailed { key, token, error });
                    return;
                }
            },
            _ => {}
        }
    }
    let _ = events.send(RuntimeMessage::ItemVanished { key, token });
}

pub async fn run_name_owner_watch(conn: zbus::Connection, events: AsyncSender<RuntimeMessage>) {
    let proxy = match zbus::fdo::DBusProxy::new(&conn).await {
        Ok(proxy) => proxy,
        Err(error) => {
            let _ = events.send(RuntimeMessage::BackgroundError(format!(
                "name owner watch unavailable: {error}"
            )));
            return;
        }
    };
    let mut stream = match proxy.receive_name_owner_changed().await {
        Ok(stream) => stream,
        Err(error) => {
            let _ = events.send(RuntimeMessage::BackgroundError(format!(
                "name owner watch unavailable: {error}"
            )));
            return;
        }
    };
    while let Some(signal) = next_stream(&mut stream).await {
        let Ok(args) = signal.args() else {
            continue;
        };
        let vanished = args.new_owner().as_ref().is_none();
        if !events.send(RuntimeMessage::NameOwnerChanged {
            name: args.name().as_str().to_owned(),
            vanished,
        }) {
            break;
        }
    }
}

pub async fn dispatch_command(
    conn: zbus::Connection,
    service: String,
    path: String,
    action: TrayAction,
) {
    let Ok(proxy) = zbus::Proxy::new_owned(conn, service, path, ITEM_INTERFACE).await else {
        return;
    };
    let _ = match action {
        TrayAction::Activate { x, y } => proxy.call_noreply("Activate", &(x, y)).await,
        TrayAction::SecondaryActivate { x, y } => {
            proxy.call_noreply("SecondaryActivate", &(x, y)).await
        }
        TrayAction::ContextMenu { x, y } => proxy.call_noreply("ContextMenu", &(x, y)).await,
        TrayAction::Scroll { delta, horizontal } => {
            let orientation = if horizontal { "horizontal" } else { "vertical" };
            proxy.call_noreply("Scroll", &(delta, orientation)).await
        }
        TrayAction::MenuAboutToShow | TrayAction::MenuActivate { .. } => return,
    };
}

pub async fn remove_item(
    conn: &zbus::Connection,
    watcher_state: &Arc<Mutex<WatcherState>>,
    store: &mut TrayStore,
    item_tasks: &mut HashMap<String, zbus::Task<()>>,
    item_tokens: &mut HashMap<String, u64>,
    menu_tasks: &mut HashMap<String, zbus::Task<()>>,
    menu_tokens: &mut HashMap<String, u64>,
    menu_paths: &mut HashMap<String, String>,
    key: &str,
) -> bool {
    item_tasks.remove(key);
    item_tokens.remove(key);
    menu_tasks.remove(key);
    menu_tokens.remove(key);
    menu_paths.remove(key);
    let removed = store.unregister(key);
    let normalized = {
        let mut state = lock_watcher(watcher_state);
        state
            .registrations
            .iter()
            .position(|registration| registration.key() == key)
            .map(|index| state.registrations.remove(index).normalized())
    };
    if let Some(normalized) = normalized {
        let _ = conn
            .emit_signal(
                None::<&str>,
                WATCHER_PATH,
                WATCHER_INTERFACE,
                "StatusNotifierItemUnregistered",
                &(normalized.as_str(),),
            )
            .await;
    }
    removed
}

pub async fn runtime_main(
    messages_rx: AsyncReceiver<RuntimeMessage>,
    messages_tx: AsyncSender<RuntimeMessage>,
    snapshot: Arc<Mutex<Arc<TraySnapshot>>>,
    event_tx: SyncSender<TrayEvent>,
) {
    let mut store = TrayStore::new();
    let mut publisher = Publisher::new(snapshot, event_tx);
    let watcher_state = Arc::new(Mutex::new(WatcherState::default()));
    let iface = WatcherIface {
        state: watcher_state.clone(),
        events: messages_tx.clone(),
    };

    let build_result: Result<zbus::Connection, zbus::Error> = async {
        let builder = zbus::connection::Builder::session()?
            .serve_at(WATCHER_PATH, iface)?
            .name(WATCHER_BUS_NAME)?
            .method_timeout(ITEM_CALL_TIMEOUT);
        builder.build().await
    }
    .await;
    let conn = match build_result {
        Ok(conn) => conn,
        Err(error) => {
            publisher.error(
                &mut store,
                format!("status notifier watcher unavailable: {error}"),
            );
            return;
        }
    };

    let owner_task = {
        let conn_clone = conn.clone();
        let events = messages_tx.clone();
        conn.executor().spawn(
            async move {
                run_name_owner_watch(conn_clone, events).await;
            },
            "tray-name-owner",
        )
    };

    // Register Bwliss itself as a StatusNotifierHost. The optional well-known
    // host name is best-effort; the watcher property/signal is authoritative.
    let _ = conn.request_name(HOST_BUS_NAME).await;
    {
        let mut state = lock_watcher(&watcher_state);
        state.host_registered = true;
    }
    if store.set_host_registered(true) {
        let _ = conn
            .emit_signal(
                None::<&str>,
                WATCHER_PATH,
                WATCHER_INTERFACE,
                "StatusNotifierHostRegistered",
                &(),
            )
            .await;
        publisher.publish(&store);
    }

    let mut item_tasks: HashMap<String, zbus::Task<()>> = HashMap::new();
    let mut item_tokens: HashMap<String, u64> = HashMap::new();
    let mut menu_tasks: HashMap<String, zbus::Task<()>> = HashMap::new();
    let mut menu_tokens: HashMap<String, u64> = HashMap::new();
    let mut menu_paths: HashMap<String, String> = HashMap::new();
    let mut next_token: u64 = 1;
    let mut next_menu_token: u64 = 1;

    while let Some(message) = messages_rx.recv().await {
        publisher.flush_pending();
        match message {
            RuntimeMessage::Register(registration) => {
                let key = registration.key();
                if !store.register(&registration) {
                    continue;
                }
                let token = next_token;
                next_token = next_token.wrapping_add(1);
                item_tokens.insert(key.clone(), token);
                let conn_clone = conn.clone();
                let events = messages_tx.clone();
                let task_registration = registration.clone();
                let task = conn.executor().spawn(
                    async move {
                        run_item_task(conn_clone, task_registration, token, events).await;
                    },
                    "tray-item",
                );
                if let Some(old_task) = item_tasks.insert(key, task) {
                    drop(old_task);
                }
                publisher.publish(&store);
            }
            RuntimeMessage::Unregister(registration) => {
                let key = registration.key();
                let removed = remove_item(
                    &conn,
                    &watcher_state,
                    &mut store,
                    &mut item_tasks,
                    &mut item_tokens,
                    &mut menu_tasks,
                    &mut menu_tokens,
                    &mut menu_paths,
                    &key,
                )
                .await;
                if removed {
                    publisher.publish(&store);
                }
            }
            RuntimeMessage::HostRegistered => {
                if store.set_host_registered(true) {
                    publisher.publish(&store);
                }
            }
            RuntimeMessage::ItemUpdated {
                key,
                token,
                mut item,
            } => {
                if item_tokens.get(&key) != Some(&token) {
                    continue;
                }
                let previous = store.item(&key).cloned();
                if let Some(previous) = previous.as_ref() {
                    if previous.menu_path == item.menu_path {
                        item.menu = previous.menu.clone();
                    }
                }
                if store.update_item(item) {
                    publisher.publish(&store);
                }
                let Some(current) = store.item(&key).cloned() else {
                    continue;
                };
                match current.menu_path.clone() {
                    Some(menu_path) => {
                        let needs_spawn = menu_paths.get(&key) != Some(&menu_path)
                            || !menu_tasks.contains_key(&key);
                        if needs_spawn {
                            let menu_token = next_menu_token;
                            next_menu_token = next_menu_token.wrapping_add(1);
                            menu_tokens.insert(key.clone(), menu_token);
                            menu_paths.insert(key.clone(), menu_path.clone());
                            let conn_clone = conn.clone();
                            let events = messages_tx.clone();
                            let task = conn.executor().spawn(
                                run_menu_task(
                                    conn_clone,
                                    current.service.clone(),
                                    menu_path,
                                    key.clone(),
                                    menu_token,
                                    events,
                                ),
                                "tray-menu",
                            );
                            if let Some(old_task) = menu_tasks.insert(key.clone(), task) {
                                drop(old_task);
                            }
                            if store.update_menu(&key, None) {
                                publisher.publish(&store);
                            }
                        }
                    }
                    None => {
                        if menu_tasks.remove(&key).is_some() {
                            menu_tokens.remove(&key);
                            menu_paths.remove(&key);
                            if store.update_menu(&key, None) {
                                publisher.publish(&store);
                            }
                        }
                    }
                }
            }
            RuntimeMessage::MenuUpdated { key, token, menu } => {
                if menu_tokens.get(&key) != Some(&token) {
                    continue;
                }
                if store.update_menu(&key, Some(menu)) {
                    publisher.publish(&store);
                }
            }
            RuntimeMessage::ItemFailed { key, token, error } => {
                if item_tokens.get(&key) != Some(&token) {
                    continue;
                }
                remove_item(
                    &conn,
                    &watcher_state,
                    &mut store,
                    &mut item_tasks,
                    &mut item_tokens,
                    &mut menu_tasks,
                    &mut menu_tokens,
                    &mut menu_paths,
                    &key,
                )
                .await;
                publisher.error(&mut store, format!("tray item {key}: {error}"));
            }
            RuntimeMessage::ItemVanished { key, token } => {
                if item_tokens.get(&key) != Some(&token) {
                    continue;
                }
                if remove_item(
                    &conn,
                    &watcher_state,
                    &mut store,
                    &mut item_tasks,
                    &mut item_tokens,
                    &mut menu_tasks,
                    &mut menu_tokens,
                    &mut menu_paths,
                    &key,
                )
                .await
                {
                    publisher.publish(&store);
                }
            }
            RuntimeMessage::NameOwnerChanged { name, vanished } => {
                if !vanished {
                    continue;
                }
                let mut keys: Vec<String> = store
                    .items()
                    .iter()
                    .filter(|item| item.service == name)
                    .map(|item| item.key.clone())
                    .collect();
                {
                    let state = lock_watcher(&watcher_state);
                    for registration in &state.registrations {
                        if registration.service == name {
                            let key = registration.key();
                            if !keys.contains(&key) {
                                keys.push(key);
                            }
                        }
                    }
                }
                let mut any_removed = false;
                for key in keys {
                    any_removed |= remove_item(
                        &conn,
                        &watcher_state,
                        &mut store,
                        &mut item_tasks,
                        &mut item_tokens,
                        &mut menu_tasks,
                        &mut menu_tokens,
                        &mut menu_paths,
                        &key,
                    )
                    .await;
                }
                if any_removed {
                    publisher.publish(&store);
                }
            }
            RuntimeMessage::BackgroundError(error) => {
                publisher.error(&mut store, error);
            }
            RuntimeMessage::Command(command) => {
                let Some(item) = store.item(&command.key) else {
                    continue;
                };
                let service = item.service.clone();
                let action = command.action;
                match action {
                    TrayAction::MenuAboutToShow | TrayAction::MenuActivate { .. } => {
                        let Some(menu_path) = item.menu_path.clone() else {
                            continue;
                        };
                        let token = menu_tokens.get(&command.key).copied().unwrap_or(0);
                        let conn_clone = conn.clone();
                        let events = messages_tx.clone();
                        let key = command.key.clone();
                        conn.executor()
                            .spawn(
                                async move {
                                    handle_menu_event(
                                        conn_clone, service, menu_path, key, token, events, action,
                                    )
                                    .await;
                                },
                                "tray-menu-event",
                            )
                            .detach();
                    }
                    action => {
                        let path = item.path.clone();
                        let conn_clone = conn.clone();
                        conn.executor()
                            .spawn(
                                async move {
                                    dispatch_command(conn_clone, service, path, action).await;
                                },
                                "tray-command",
                            )
                            .detach();
                    }
                }
            }
            RuntimeMessage::Shutdown => break,
        }
    }

    item_tasks.clear();
    item_tokens.clear();
    menu_tasks.clear();
    menu_tokens.clear();
    menu_paths.clear();
    drop(owner_task);
    let _ = conn.clone().close().await;
}

// ---------------------------------------------------------------------------
// Public service handle
// ---------------------------------------------------------------------------

/// Handle to the background tray service.
///
/// Dropping or calling [`TrayService::shutdown`] signals the background thread
/// to cancel item tasks, close its D-Bus connection and exit. Tests never call
/// [`TrayService::spawn`]; all tests exercise pure helpers instead.
pub struct TrayService {
    snapshot: Arc<Mutex<Arc<TraySnapshot>>>,
    messages: AsyncSender<RuntimeMessage>,
    join: Option<JoinHandle<()>>,
}

impl TrayService {
    /// Start the background watcher/host/item client thread.
    ///
    /// Returns the service handle and a bounded receiver of [`TrayEvent`]
    /// notifications. The receiver may be dropped at any time; the service
    /// continues updating [`TrayService::snapshot`].
    pub fn spawn() -> (Self, Receiver<TrayEvent>) {
        let (event_tx, event_rx) = mpsc::sync_channel(EVENT_QUEUE_CAPACITY);
        let (messages_tx, messages_rx) = async_channel();
        let snapshot = Arc::new(Mutex::new(Arc::new(TraySnapshot::default())));

        let thread_snapshot = snapshot.clone();
        let thread_messages_tx = messages_tx.clone();
        let thread_event_tx = event_tx.clone();
        let spawn_result = atomical::spawn_named("bwliss-tray", move || {
            zbus::block_on(runtime_main(
                messages_rx,
                thread_messages_tx,
                thread_snapshot,
                thread_event_tx,
            ));
        });

        let join = match spawn_result {
            Ok(join) => Some(join),
            Err(error) => {
                let message = format!("failed to start tray thread: {error}");
                atomical::log_error!("systematics: {message}");
                let failed = Arc::new(TraySnapshot {
                    error: Some(message.clone()),
                    ..TraySnapshot::default()
                });
                *lock_snapshot(&snapshot) = failed.clone();
                let _ = event_tx.try_send(TrayEvent::Error(message));
                let _ = event_tx.try_send(TrayEvent::Snapshot(failed));
                None
            }
        };

        (
            Self {
                snapshot,
                messages: messages_tx,
                join,
            },
            event_rx,
        )
    }

    /// A tray without the background thread. It stays empty, for programs that
    /// share this code but do not show the tray.
    pub fn idle() -> (Self, Receiver<TrayEvent>) {
        let (_, event_rx) = mpsc::sync_channel(1);
        let (messages, _) = async_channel();
        let service = Self {
            snapshot: Arc::new(Mutex::new(Arc::new(TraySnapshot::default()))),
            messages,
            join: None,
        };
        (service, event_rx)
    }

    /// Latest immutable snapshot. Safe to call from the UI thread every frame.
    pub fn snapshot(&self) -> Arc<TraySnapshot> {
        lock_snapshot(&self.snapshot).clone()
    }

    /// Ask the item to activate at screen coordinates `(x, y)`.
    pub fn activate(&self, item_key: &str, x: i32, y: i32) -> bool {
        self.send_command(item_key, TrayAction::Activate { x, y })
    }

    /// Ask the item to perform its secondary activation action.
    pub fn secondary_activate(&self, item_key: &str, x: i32, y: i32) -> bool {
        self.send_command(item_key, TrayAction::SecondaryActivate { x, y })
    }

    /// Ask the item to open its context menu at `(x, y)`.
    pub fn context_menu(&self, item_key: &str, x: i32, y: i32) -> bool {
        self.send_command(item_key, TrayAction::ContextMenu { x, y })
    }

    /// Ask the item to scroll vertically by `delta`.
    pub fn scroll(&self, item_key: &str, delta: i32) -> bool {
        self.send_command(
            item_key,
            TrayAction::Scroll {
                delta,
                horizontal: false,
            },
        )
    }

    /// Ask the item to scroll horizontally by `delta`.
    pub fn scroll_horizontal(&self, item_key: &str, delta: i32) -> bool {
        self.send_command(
            item_key,
            TrayAction::Scroll {
                delta,
                horizontal: true,
            },
        )
    }

    /// Notify an item's DBusMenu that its menu is about to open (root id 0).
    pub fn menu_about_to_show(&self, item_key: &str) -> bool {
        self.send_command(item_key, TrayAction::MenuAboutToShow)
    }

    /// Activate a DBusMenu entry for an item (`Event(id, "clicked", ...)`).
    pub fn menu_activate(&self, item_key: &str, menu_id: i32) -> bool {
        self.send_command(item_key, TrayAction::MenuActivate { id: menu_id })
    }

    fn send_command(&self, item_key: &str, action: TrayAction) -> bool {
        self.messages.send(RuntimeMessage::Command(TrayCommand {
            key: item_key.to_owned(),
            action,
        }))
    }

    /// Stop the background thread and wait briefly for it to close its
    /// connection. Idempotent; also called from `Drop`. The join is bounded so
    /// a stuck session bus during startup cannot hang shell exit.
    pub fn shutdown(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.messages.send(RuntimeMessage::Shutdown);
            for _ in 0..20 {
                if join.is_finished() {
                    let _ = join.join();
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            // Best effort: drop the handle and let the OS reclaim the thread
            // once any pending D-Bus handshake times out.
        }
    }
}

impl Drop for TrayService {
    fn drop(&mut self) {
        self.shutdown();
    }
}
