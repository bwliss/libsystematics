// SPDX-License-Identifier: MIT
//! StatusNotifierWatcher D-Bus interface and async channel plumbing.

use super::*;

// ---------------------------------------------------------------------------
// D-Bus watcher interface
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct WatcherState {
    pub registrations: Vec<TrayRegistration>,
    pub host_registered: bool,
}

pub struct WatcherIface {
    pub state: Arc<Mutex<WatcherState>>,
    pub events: AsyncSender<RuntimeMessage>,
}

pub fn lock_watcher(state: &Mutex<WatcherState>) -> MutexGuard<'_, WatcherState> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl WatcherIface {
    async fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let registration = TrayRegistration::parse(&service).ok_or_else(|| {
            zbus::fdo::Error::InvalidArgs(format!(
                "invalid StatusNotifierItem registration: {service}"
            ))
        })?;
        let normalized = registration.normalized();
        {
            let mut state = lock_watcher(&self.state);
            if state
                .registrations
                .iter()
                .any(|existing| existing.key() == normalized)
            {
                return Ok(());
            }
            if state.registrations.len() >= MAX_TRAY_ITEMS {
                return Err(zbus::fdo::Error::LimitsExceeded(format!(
                    "at most {MAX_TRAY_ITEMS} tray items are supported"
                )));
            }
            state.registrations.push(registration.clone());
        }
        let _ = self.events.send(RuntimeMessage::Register(registration));
        let _ = Self::status_notifier_item_registered(emitter, normalized.as_str()).await;
        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        service: String,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        if !is_valid_service_name(&service) {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "invalid StatusNotifierHost service: {service}"
            )));
        }
        let newly_registered = {
            let mut state = lock_watcher(&self.state);
            let changed = !state.host_registered;
            state.host_registered = true;
            changed
        };
        if newly_registered {
            let _ = self.events.send(RuntimeMessage::HostRegistered);
            let _ = Self::status_notifier_host_registered(emitter).await;
        }
        Ok(())
    }

    /// Non-standard convenience method for clients that explicitly unregister.
    async fn unregister_status_notifier_item(
        &self,
        service: String,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let registration = TrayRegistration::parse(&service).ok_or_else(|| {
            zbus::fdo::Error::InvalidArgs(format!(
                "invalid StatusNotifierItem registration: {service}"
            ))
        })?;
        let key = registration.key();
        let removed = {
            let mut state = lock_watcher(&self.state);
            match state
                .registrations
                .iter()
                .position(|existing| existing.key() == key)
            {
                Some(index) => Some(state.registrations.remove(index)),
                None => None,
            }
        };
        if let Some(removed) = removed {
            let normalized = removed.normalized();
            let _ = self.events.send(RuntimeMessage::Unregister(removed));
            let _ = Self::status_notifier_item_unregistered(emitter, normalized.as_str()).await;
        }
        Ok(())
    }

    #[zbus(property, name = "RegisteredStatusNotifierItems")]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        let state = lock_watcher(&self.state);
        state
            .registrations
            .iter()
            .map(TrayRegistration::normalized)
            .collect()
    }

    #[zbus(property, name = "IsStatusNotifierHostRegistered")]
    fn is_status_notifier_host_registered(&self) -> bool {
        lock_watcher(&self.state).host_registered
    }

    #[zbus(property(emits_changed_signal = "const"), name = "ProtocolVersion")]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: zbus::object_server::SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: zbus::object_server::SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(
        emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;
}

/// Thread-safe, single-producer/multi-consumer internal message channel built
/// on std only so the tray runtime needs no extra async runtime dependency.
pub struct AsyncChannel<T> {
    pub state: Mutex<ChannelState<T>>,
}

pub struct ChannelState<T> {
    pub queue: VecDeque<T>,
    pub waker: Option<Waker>,
    pub closed: bool,
}

pub struct AsyncSender<T> {
    pub channel: Arc<AsyncChannel<T>>,
}

pub struct AsyncReceiver<T> {
    pub channel: Arc<AsyncChannel<T>>,
}

pub fn async_channel<T>() -> (AsyncSender<T>, AsyncReceiver<T>) {
    let channel = Arc::new(AsyncChannel {
        state: Mutex::new(ChannelState {
            queue: VecDeque::new(),
            waker: None,
            closed: false,
        }),
    });
    (
        AsyncSender {
            channel: channel.clone(),
        },
        AsyncReceiver { channel },
    )
}

impl<T> Clone for AsyncSender<T> {
    fn clone(&self) -> Self {
        Self {
            channel: self.channel.clone(),
        }
    }
}

impl<T> AsyncSender<T> {
    pub fn send(&self, value: T) -> bool {
        let waker = {
            let mut state = self
                .channel
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.closed {
                return false;
            }
            state.queue.push_back(value);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        true
    }
}

impl<T> AsyncReceiver<T> {
    pub fn recv(&self) -> RecvFuture<'_, T> {
        RecvFuture { receiver: self }
    }

    pub fn poll_recv(&self, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let mut state = self
            .channel
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(value) = state.queue.pop_front() {
            return Poll::Ready(Some(value));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        match &mut state.waker {
            Some(waker) if waker.will_wake(cx.waker()) => {}
            slot => *slot = Some(cx.waker().clone()),
        }
        Poll::Pending
    }
}

impl<T> Drop for AsyncReceiver<T> {
    fn drop(&mut self) {
        let waker = {
            let mut state = self
                .channel
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.closed = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

pub struct RecvFuture<'a, T> {
    pub receiver: &'a AsyncReceiver<T>,
}

impl<T> Future for RecvFuture<'_, T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.receiver.poll_recv(cx)
    }
}
