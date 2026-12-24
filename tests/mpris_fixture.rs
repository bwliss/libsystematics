// SPDX-License-Identifier: MIT
//! End-to-end MPRIS checks against a private D-Bus session bus.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use systematics::media::{LoopStatus, MprisClient};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const BUS_NAME: &str = "org.mpris.MediaPlayer2.Fixture";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";

#[derive(Clone)]
struct State {
    playing: bool,
    track: usize,
    position_us: i64,
    volume: f64,
    shuffle: bool,
    loop_status: String,
    raised: u32,
}

const TRACKS: [(&str, &str, &str, i64); 2] = [
    (
        "Fixture One",
        "Alpha",
        "file:///tmp/fixture-one.jpg",
        180_000_000,
    ),
    (
        "Fixture Two",
        "Beta",
        "file:///tmp/fixture-two.jpg",
        120_000_000,
    ),
];
const TRACK_IDS: [&str; 2] = ["/track/one", "/track/two"];

struct BusGuard(Child);

impl Drop for BusGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_bus() -> (BusGuard, String) {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn private dbus-daemon");
    let stdout = child.stdout.take().expect("dbus-daemon stdout");
    let mut address = String::new();
    BufReader::new(stdout)
        .read_line(&mut address)
        .expect("read bus address");
    (BusGuard(child), address.trim().to_owned())
}

fn track_metadata(index: usize) -> HashMap<String, OwnedValue> {
    let (title, artist, art, length) = TRACKS[index];
    let mut map = HashMap::new();
    map.insert(
        "xesam:title".to_owned(),
        OwnedValue::try_from(Value::from(title)).unwrap(),
    );
    map.insert(
        "xesam:artist".to_owned(),
        OwnedValue::try_from(Value::from(vec![artist.to_owned()])).unwrap(),
    );
    map.insert(
        "mpris:artUrl".to_owned(),
        OwnedValue::try_from(Value::from(art)).unwrap(),
    );
    map.insert("mpris:length".to_owned(), OwnedValue::from(length));
    map.insert(
        "mpris:trackid".to_owned(),
        OwnedValue::try_from(Value::from(ObjectPath::from_static_str_unchecked(
            TRACK_IDS[index],
        )))
        .unwrap(),
    );
    map
}

struct RootIface(Arc<Mutex<State>>);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl RootIface {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Fixture Player".to_owned()
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    fn raise(&mut self) {
        self.0.lock().unwrap().raised += 1;
    }
}

struct PlayerIface(Arc<Mutex<State>>);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerIface {
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.0.lock().unwrap().shuffle
    }

    #[zbus(property)]
    fn set_shuffle(&mut self, value: bool) {
        self.0.lock().unwrap().shuffle = value;
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        self.0.lock().unwrap().loop_status.clone()
    }

    #[zbus(property)]
    fn set_loop_status(&mut self, value: String) {
        self.0.lock().unwrap().loop_status = value;
    }
    #[zbus(property)]
    fn playback_status(&self) -> String {
        if self.0.lock().unwrap().playing {
            "Playing"
        } else {
            "Paused"
        }
        .to_owned()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        track_metadata(self.0.lock().unwrap().track)
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.0.lock().unwrap().position_us
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.0.lock().unwrap().volume
    }

    #[zbus(property)]
    fn set_volume(&mut self, value: f64) {
        self.0.lock().unwrap().volume = value;
    }

    async fn play_pause(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        {
            let mut state = self.0.lock().unwrap();
            state.playing = !state.playing;
        }
        self.playback_status_changed(&emitter).await.unwrap();
    }

    async fn play(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.0.lock().unwrap().playing = true;
        self.playback_status_changed(&emitter).await.unwrap();
    }

    async fn pause(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.0.lock().unwrap().playing = false;
        self.playback_status_changed(&emitter).await.unwrap();
    }

    async fn stop(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.0.lock().unwrap().playing = false;
        self.playback_status_changed(&emitter).await.unwrap();
    }

    async fn next(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        {
            let mut state = self.0.lock().unwrap();
            state.track = (state.track + 1) % TRACKS.len();
            state.position_us = 0;
        }
        self.metadata_changed(&emitter).await.unwrap();
        self.position_changed(&emitter).await.unwrap();
    }

    async fn previous(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        {
            let mut state = self.0.lock().unwrap();
            state.track = (state.track + TRACKS.len() - 1) % TRACKS.len();
            state.position_us = 0;
        }
        self.metadata_changed(&emitter).await.unwrap();
    }

    fn set_position(&mut self, _track: ObjectPath<'_>, position_us: i64) {
        self.0.lock().unwrap().position_us = position_us;
    }
}

struct TrackListIface;

#[zbus::interface(name = "org.mpris.MediaPlayer2.TrackList")]
impl TrackListIface {
    #[zbus(property)]
    fn tracks(&self) -> Vec<ObjectPath<'static>> {
        TRACK_IDS
            .iter()
            .map(|path| ObjectPath::from_static_str_unchecked(path).into_owned())
            .collect()
    }

    fn get_tracks_metadata(&self, tracks: Vec<ObjectPath<'_>>) -> Vec<HashMap<String, OwnedValue>> {
        tracks
            .iter()
            .filter_map(|path| {
                TRACK_IDS
                    .iter()
                    .position(|id| *id == path.as_str())
                    .map(track_metadata)
            })
            .collect()
    }
}

#[test]
fn mpris_fixture_discovery_metadata_updates_and_actions() {
    let (_bus, address) = spawn_bus();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);

    let state = Arc::new(Mutex::new(State {
        playing: true,
        track: 0,
        position_us: 1_250_000,
        volume: 1.0,
        shuffle: false,
        loop_status: "None".to_owned(),
        raised: 0,
    }));
    let _server = zbus::blocking::connection::Builder::session()
        .unwrap()
        .serve_at(PLAYER_PATH, RootIface(Arc::clone(&state)))
        .unwrap()
        .serve_at(PLAYER_PATH, PlayerIface(Arc::clone(&state)))
        .unwrap()
        .serve_at(PLAYER_PATH, TrackListIface)
        .unwrap()
        .name(BUS_NAME)
        .unwrap()
        .build()
        .unwrap();

    let client = MprisClient::session().unwrap();

    // discovery
    let players = client.players().unwrap();
    assert_eq!(players.len(), 1, "players: {players:?}");
    assert_eq!(players[0].instance, "Fixture");
    assert_eq!(players[0].name, "Fixture Player");
    assert_eq!(
        players[0].status,
        Some(systematics::media::PlaybackState::Playing)
    );

    // metadata
    let metadata = client.metadata("Fixture").unwrap().unwrap();
    assert_eq!(metadata.title, "Fixture One");
    assert_eq!(metadata.artist, "Alpha");
    assert_eq!(
        metadata.art_url.as_deref(),
        Some("file:///tmp/fixture-one.jpg")
    );
    assert_eq!(metadata.length_ms, Some(180_000));
    assert_eq!(metadata.position_ms, Some(1250));
    assert_eq!(client.volume("Fixture").unwrap(), 1.0);

    // playback updates through actions
    client.next("Fixture").unwrap();
    let updated = client.metadata("Fixture").unwrap().unwrap();
    assert_eq!(updated.title, "Fixture Two");
    assert_eq!(updated.length_ms, Some(120_000));
    client.play_pause("Fixture").unwrap();
    assert_eq!(
        client.metadata("Fixture").unwrap().unwrap().status,
        systematics::media::PlaybackState::Paused
    );
    client.play("Fixture").unwrap();
    assert_eq!(
        client.metadata("Fixture").unwrap().unwrap().status,
        systematics::media::PlaybackState::Playing
    );
    client.previous("Fixture").unwrap();
    assert_eq!(
        client.metadata("Fixture").unwrap().unwrap().title,
        "Fixture One"
    );

    // seek + raise
    client.seek("Fixture", 5_000).unwrap();
    assert_eq!(
        client.metadata("Fixture").unwrap().unwrap().position_ms,
        Some(5_000)
    );
    assert_eq!(state.lock().unwrap().raised, 0);
    client.raise("Fixture").unwrap();
    assert_eq!(state.lock().unwrap().raised, 1);

    // queue
    let queue = client.queue("Fixture").unwrap();
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0].title, "Fixture One");
    assert_eq!(queue[1].artist, "Beta");

    // property-change signal after a volume action
    let mut signals = client.watch_playback("Fixture").unwrap();
    client.set_volume("Fixture", 0.4).unwrap();
    let message = signals.next().expect("PropertiesChanged signal").unwrap();
    let (interface, changed, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
        message.body().deserialize_unchecked().unwrap();
    assert_eq!(interface, "org.mpris.MediaPlayer2.Player");
    assert!(changed.contains_key("Volume"));
    assert_eq!(client.volume("Fixture").unwrap(), 0.4);

    // controls, shuffle, loop status
    let controls = client.controls("Fixture").unwrap();
    assert!(controls.loaded);
    assert_eq!(controls.identity.as_deref(), Some("Fixture Player"));
    assert!(controls.can_raise && controls.can_seek_now() && controls.can_toggle_playing());
    assert_eq!(controls.shuffle, Some(false));
    assert_eq!(controls.loop_status, Some(LoopStatus::None));
    assert_eq!(controls.volume, Some(0.4));
    client.set_shuffle("Fixture", true).unwrap();
    client
        .set_loop_status("Fixture", LoopStatus::Playlist)
        .unwrap();
    let updated_controls = client.controls("Fixture").unwrap();
    assert_eq!(updated_controls.shuffle, Some(true));
    assert_eq!(updated_controls.loop_status, Some(LoopStatus::Playlist));
    client
        .set_loop_status("Fixture", LoopStatus::Track)
        .unwrap();
    assert_eq!(
        client.controls("Fixture").unwrap().loop_status,
        Some(LoopStatus::Track)
    );

    // invalid input and missing players stay errors, not panics
    assert!(client.metadata("bad instance!").is_err());
    assert!(client.set_volume("Fixture", 1.5).is_err());
    assert!(client.queue("missing").is_err());
    assert!(client.controls("missing").is_err());
    assert!(client.set_shuffle("missing", true).is_err());
    assert!(client.set_loop_status("missing", LoopStatus::None).is_err());
}
