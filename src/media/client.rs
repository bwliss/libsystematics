// SPDX-License-Identifier: MIT
//! Blocking MPRIS client over a caller-supplied D-Bus connection.

use std::collections::HashMap;

use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{ObjectPath, OwnedValue};

use crate::ServiceError;

use super::{
    clean_art_url, clean_field, controls_from_mpris_props, owned_value_artist, owned_value_string,
    parse_playback_state, queue_from_mpris_metadata, sanitize_player_instance, LoopStatus,
    MediaControls, MediaStatus, PlayerSummary, QueueEntry,
};

/// Best-effort queue query on the session bus. Returns an empty queue when
/// the bus, player or TrackList interface is unavailable.
pub fn query_mpris_queue(instance: &str) -> Vec<QueueEntry> {
    MprisClient::session()
        .and_then(|client| client.queue(instance))
        .unwrap_or_default()
}

const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const TRACK_LIST_IFACE: &str = "org.mpris.MediaPlayer2.TrackList";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";

fn dbus_error(err: impl std::fmt::Display) -> ServiceError {
    ServiceError::Unavailable(format!("mpris: {err}"))
}

fn metadata_map(value: &OwnedValue) -> Result<HashMap<String, OwnedValue>, ServiceError> {
    let dict: zbus::zvariant::Dict<'_, '_> = value
        .downcast_ref()
        .map_err(|err| ServiceError::InvalidOutput(format!("metadata dict: {err}")))?;
    let mut out = HashMap::new();
    for (key, value) in dict.iter() {
        let (key, value) = (unwrapped(&key), unwrapped(&value));
        if let (Ok(key), Ok(value)) = (String::try_from(key), OwnedValue::try_from(value.clone())) {
            out.insert(key, value);
        }
    }
    Ok(out)
}

fn unwrapped<'a>(mut value: &'a zbus::zvariant::Value<'a>) -> &'a zbus::zvariant::Value<'a> {
    while let zbus::zvariant::Value::Value(inner) = value {
        value = inner;
    }
    value
}

/// Direct MPRIS client. All calls are blocking; use it off the render thread.
#[derive(Clone, Debug)]
pub struct MprisClient {
    connection: Connection,
}

impl MprisClient {
    pub fn session() -> Result<Self, ServiceError> {
        Ok(Self {
            connection: Connection::session().map_err(dbus_error)?,
        })
    }

    pub fn new(connection: Connection) -> Self {
        Self { connection }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Lists active MPRIS players, enriching names with identity and status.
    pub fn players(&self) -> Result<Vec<PlayerSummary>, ServiceError> {
        let bus = zbus::blocking::fdo::DBusProxy::new(&self.connection).map_err(dbus_error)?;
        let names = bus.list_names().map_err(dbus_error)?;
        let mut out = Vec::new();
        for name in names {
            let Some(instance) = name.as_str().strip_prefix("org.mpris.MediaPlayer2.") else {
                continue;
            };
            let Some(instance) = sanitize_player_instance(instance) else {
                continue;
            };
            let name = self
                .get_property(&instance, ROOT_IFACE, "Identity")
                .ok()
                .and_then(|value| String::try_from(value).ok())
                .map(|value| clean_field(&value))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| instance.clone());
            let status = self
                .get_property(&instance, PLAYER_IFACE, "PlaybackStatus")
                .ok()
                .and_then(|value| String::try_from(value).ok())
                .and_then(|value| parse_playback_state(&value));
            out.push(PlayerSummary {
                instance,
                name,
                status,
                ..PlayerSummary::default()
            });
        }
        Ok(out)
    }

    /// Reads one player's current track, position and playback state.
    pub fn metadata(&self, instance: &str) -> Result<Option<MediaStatus>, ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let status = self.get_property(&instance, PLAYER_IFACE, "PlaybackStatus")?;
        let status = String::try_from(status)
            .ok()
            .and_then(|value| parse_playback_state(&value))
            .ok_or_else(|| ServiceError::InvalidOutput(format!("{instance}: playback status")))?;
        let metadata = self.get_property(&instance, PLAYER_IFACE, "Metadata")?;
        let metadata = metadata_map(&metadata)?;
        let title = metadata
            .get("xesam:title")
            .map(owned_value_string)
            .unwrap_or_default();
        let artist = metadata
            .get("xesam:artist")
            .map(owned_value_artist)
            .unwrap_or_default();
        let art_url = metadata
            .get("mpris:artUrl")
            .map(owned_value_string)
            .and_then(|value| clean_art_url(&value));
        let length_ms = metadata
            .get("mpris:length")
            .and_then(|value| i64::try_from(value).ok())
            .filter(|micros| *micros >= 0)
            .map(|micros| micros as u64 / 1000);
        let position_ms = self
            .get_property(&instance, PLAYER_IFACE, "Position")
            .ok()
            .and_then(|value| i64::try_from(value).ok())
            .filter(|micros| *micros >= 0)
            .map(|micros| micros as u64 / 1000);
        let player = self
            .get_property(&instance, ROOT_IFACE, "Identity")
            .ok()
            .and_then(|value| String::try_from(value).ok())
            .map(|value| clean_field(&value))
            .filter(|value| !value.is_empty())
            .unwrap_or(instance);
        Ok(Some(MediaStatus {
            player,
            status,
            title,
            artist,
            art_url,
            position_ms,
            length_ms,
        }))
    }

    /// Reads the player's `org.mpris.MediaPlayer2.TrackList`.
    pub fn queue(&self, instance: &str) -> Result<Vec<QueueEntry>, ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let destination = format!("org.mpris.MediaPlayer2.{instance}");
        let proxy = Proxy::new(
            &self.connection,
            destination.as_str(),
            PLAYER_PATH,
            TRACK_LIST_IFACE,
        )
        .map_err(dbus_error)?;
        let tracks = proxy
            .get_property::<Vec<ObjectPath<'static>>>("Tracks")
            .map_err(dbus_error)?;
        if tracks.is_empty() {
            return Ok(Vec::new());
        }
        let metadata: Vec<HashMap<String, OwnedValue>> = proxy
            .call("GetTracksMetadata", &(tracks,))
            .map_err(dbus_error)?;
        Ok(queue_from_mpris_metadata(&metadata))
    }

    pub fn play_pause(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "PlayPause", &())
    }

    pub fn play(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "Play", &())
    }

    pub fn pause(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "Pause", &())
    }

    pub fn next(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "Next", &())
    }

    pub fn previous(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "Previous", &())
    }

    pub fn stop(&self, instance: &str) -> Result<(), ServiceError> {
        self.call_player(instance, "Stop", &())
    }

    /// Seeks to an absolute position in milliseconds.
    pub fn seek(&self, instance: &str, position_ms: u64) -> Result<(), ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let proxy = self.player_proxy(&instance)?;
        let track = self
            .get_property(&instance, PLAYER_IFACE, "Metadata")
            .ok()
            .and_then(|value| metadata_map(&value).ok())
            .and_then(|map| map.get("mpris:trackid").cloned())
            .and_then(|value| {
                value
                    .downcast_ref::<ObjectPath<'_>>()
                    .ok()
                    .map(|path| path.into_owned())
            })
            .unwrap_or_else(|| {
                ObjectPath::from_static_str(PLAYER_PATH)
                    .unwrap()
                    .into_owned()
            });
        proxy
            .call::<_, _, ()>("SetPosition", &(track, (position_ms * 1000) as i64))
            .map_err(dbus_error)
    }

    /// Sets MPRIS volume in the 0.0..=1.0 range.
    pub fn set_volume(&self, instance: &str, volume: f64) -> Result<(), ServiceError> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err(ServiceError::InvalidArgument(format!(
                "volume {volume} out of range"
            )));
        }
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let proxy = self.player_proxy(&instance)?;
        proxy.set_property("Volume", volume).map_err(dbus_error)
    }

    /// Reads MPRIS volume in the 0.0..=1.0 range.
    pub fn volume(&self, instance: &str) -> Result<f64, ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        self.get_property(&instance, PLAYER_IFACE, "Volume")?
            .downcast_ref::<f64>()
            .map_err(|err| ServiceError::InvalidOutput(format!("volume: {err}")))
    }

    /// Reads capability flags, identity, volume, shuffle and loop status in one pair of `GetAll` calls.
    pub fn controls(&self, instance: &str) -> Result<MediaControls, ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let root = self.get_all(&instance, ROOT_IFACE).unwrap_or_default();
        let player = self.get_all(&instance, PLAYER_IFACE)?;
        Ok(controls_from_mpris_props(&root, &player))
    }

    /// Sets `org.mpris.MediaPlayer2.Player.Shuffle`.
    pub fn set_shuffle(&self, instance: &str, enabled: bool) -> Result<(), ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        self.player_proxy(&instance)?
            .set_property("Shuffle", enabled)
            .map_err(dbus_error)
    }

    /// Sets `org.mpris.MediaPlayer2.Player.LoopStatus`.
    pub fn set_loop_status(&self, instance: &str, status: LoopStatus) -> Result<(), ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        self.player_proxy(&instance)?
            .set_property("LoopStatus", status.as_mpris_str())
            .map_err(dbus_error)
    }

    /// Resolves the unique D-Bus name owning `org.mpris.MediaPlayer2.{instance}`.
    pub fn name_owner(&self, instance: &str) -> Result<String, ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let bus = zbus::blocking::fdo::DBusProxy::new(&self.connection).map_err(dbus_error)?;
        let well_known = format!("org.mpris.MediaPlayer2.{instance}");
        let name = zbus::names::BusName::try_from(well_known.as_str()).map_err(dbus_error)?;
        bus.get_name_owner(name)
            .map(|owner| owner.as_str().to_owned())
            .map_err(dbus_error)
    }

    fn get_all(
        &self,
        instance: &str,
        interface: &str,
    ) -> Result<HashMap<String, OwnedValue>, ServiceError> {
        let destination = format!("org.mpris.MediaPlayer2.{instance}");
        let proxy = Proxy::new(
            &self.connection,
            destination.as_str(),
            PLAYER_PATH,
            PROPERTIES_IFACE,
        )
        .map_err(dbus_error)?;
        let raw: HashMap<String, OwnedValue> =
            proxy.call("GetAll", &(interface,)).map_err(dbus_error)?;
        let mut out = HashMap::with_capacity(raw.len());
        for (key, value) in raw {
            let inner = unwrapped(&value);
            if let Ok(owned) = OwnedValue::try_from(inner.clone()) {
                out.insert(key, owned);
            }
        }
        Ok(out)
    }

    /// Calls `org.mpris.MediaPlayer2.Raise` on the player's root object.
    pub fn raise(&self, instance: &str) -> Result<(), ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let destination = format!("org.mpris.MediaPlayer2.{instance}");
        let proxy = Proxy::new(
            &self.connection,
            destination.as_str(),
            PLAYER_PATH,
            ROOT_IFACE,
        )
        .map_err(dbus_error)?;
        proxy.call::<_, (), _>("Raise", &()).map_err(dbus_error)
    }

    /// Subscribes to property changes from the player interface.
    ///
    /// The iterator deregisters its match rule on drop; consume it off the UI
    /// thread so a slow reader cannot stall the bus.
    pub fn watch_playback(&self, instance: &str) -> Result<MessageIterator, ServiceError> {
        let _instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(PROPERTIES_IFACE)
            .map_err(dbus_error)?
            .member("PropertiesChanged")
            .map_err(dbus_error)?
            .add_arg(PLAYER_IFACE)
            .map_err(dbus_error)?
            .build();
        MessageIterator::for_match_rule(rule, &self.connection, Some(32)).map_err(dbus_error)
    }

    fn player_proxy(&self, instance: &str) -> Result<Proxy<'static>, ServiceError> {
        let destination = format!("org.mpris.MediaPlayer2.{instance}");
        Proxy::new_owned(
            self.connection.clone(),
            destination,
            PLAYER_PATH,
            PLAYER_IFACE,
        )
        .map_err(dbus_error)
    }

    fn call_player<T: zbus::zvariant::Type + zbus::export::serde::Serialize + std::fmt::Debug>(
        &self,
        instance: &str,
        method: &str,
        args: &T,
    ) -> Result<(), ServiceError> {
        let instance = sanitize_player_instance(instance)
            .ok_or_else(|| ServiceError::InvalidArgument(format!("invalid player `{instance}`")))?;
        self.player_proxy(&instance)?
            .call::<_, T, ()>(method, args)
            .map_err(dbus_error)
    }

    fn get_property(
        &self,
        instance: &str,
        interface: &str,
        name: &str,
    ) -> Result<OwnedValue, ServiceError> {
        let destination = format!("org.mpris.MediaPlayer2.{instance}");
        let proxy = Proxy::new(
            &self.connection,
            destination.as_str(),
            PLAYER_PATH,
            PROPERTIES_IFACE,
        )
        .map_err(dbus_error)?;
        proxy
            .call::<_, _, OwnedValue>("Get", &(interface, name))
            .map_err(dbus_error)
    }
}
