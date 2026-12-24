// SPDX-License-Identifier: MIT
//! Integration tests for the modular local services.

use crate::parse::*;
use crate::*;
use std::sync::{Arc, Mutex};

fn sysfs_fixture(
    name: &str,
    device: &str,
    files: &[(&str, &str)],
) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("systematics-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join(device);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, contents) in files {
        std::fs::write(dir.join(file), contents).unwrap();
    }
    (root, dir)
}

#[test]
fn battery_sysfs_service_reads_fixture() {
    let (root, _dir) = sysfs_fixture(
        "battery",
        "BAT0",
        &[
            ("capacity", "73\n"),
            ("status", "Charging\n"),
            ("present", "1\n"),
        ],
    );
    let service = SysfsBattery::new(&root);
    let status = pollster::block_on(service.status()).unwrap().unwrap();
    assert_eq!(
        status,
        BatteryStatus {
            percent: 73,
            charging: true,
            present: true
        }
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn parsers_cover_audio_network_wifi_and_bluetooth() {
    assert_eq!(
        parse_wpctl("Volume: 0.42 [MUTED]").unwrap(),
        AudioStatus {
            volume_percent: 42,
            muted: true
        }
    );
    assert_eq!(parse_wpctl("Volume: 1.90").unwrap().volume_percent, 100);
    assert!(parse_wpctl("no volume").is_none());

    let devices = "wlan0:wifi:connected:Coffee\\: Shop\neth0:ethernet:connected:LAN\n";
    let status = parse_nmcli_devices(devices, Some("*:72\n")).unwrap();
    assert!(status.connected);
    assert_eq!(status.kind, NetworkKind::Wifi);
    assert_eq!(status.label, "Coffee: Shop");
    assert_eq!(status.signal, 72);
    assert_eq!(parse_nmcli_radio("enabled\n"), Some(true));
    assert_eq!(parse_nmcli_radio("disabled\n"), Some(false));

    let wifi = parse_wifi_list("*:HomeNet:88:WPA2\n:Cafe Guest:41:--\nHomeNet:40:WPA2\n");
    assert_eq!(wifi.len(), 2);
    assert_eq!(wifi[0].ssid, "HomeNet");
    assert!(wifi[0].in_use);
    assert_eq!(wifi[1].ssid, "Cafe Guest");
    assert_eq!(wifi[1].security.is_empty(), true);

    let show = "Controller 00:11:22:33:44:55\nPowered: yes\n";
    assert_eq!(parse_bluetooth_show(show), Some(true));
    let connected = "Device AA:BB:CC:DD:EE:FF Headphones\nDevice 11:22:33:44:55:66 Mouse\n";
    assert_eq!(parse_connected_devices(connected), 2);
    assert_eq!(
        bluetooth_status_from(Some(show), Some(connected)),
        Some(BluetoothStatus {
            powered: true,
            connected: 2,
            devices: parse_bluetooth_devices(connected, true)
        })
    );
    assert_eq!(
        bluetooth_status_from(Some("Powered: no\n"), Some(connected)),
        Some(BluetoothStatus {
            powered: false,
            connected: 0,
            devices: Vec::new()
        })
    );
    let list = parse_bluetooth_devices("Device AA:BB:CC:DD:EE:FF Headphones\n", false);
    assert_eq!(list[0].name, "Headphones");
}

#[test]
fn services_call_expected_commands_with_fake_runner() {
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let log_clone = Arc::clone(&log);
    let runner = closure_runner(move |program, args| {
        log_clone
            .lock()
            .unwrap()
            .push(format!("{program} {}", args.join(" ")));
        Ok(match (program, args) {
            ("wpctl", ["get-volume", "@DEFAULT_AUDIO_SINK@"]) => "Volume: 0.50 [MUTED]\n".into(),
            ("wpctl", ["set-volume", _, _]) => String::new(),
            ("wpctl", ["set-mute", _, _]) => String::new(),
            ("nmcli", ["radio", "wifi"]) => "enabled\n".into(),
            ("nmcli", ["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]) => {
                "wlan0:wifi:connected:Home\n".into()
            }
            (
                "nmcli",
                ["-t", "-f", "IN-USE,SIGNAL", "device", "wifi", "list", "--rescan", "no"],
            ) => "*:81\n".into(),
            (
                "nmcli",
                ["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "yes"],
            ) => "*:Home:81:WPA2\n".into(),
            ("nmcli", ["device", "wifi", "connect", "Home", "password", "secret"]) => String::new(),
            ("nmcli", ["-t", "-f", "DEVICE,TYPE,STATE", "device"]) => {
                "wlan0:wifi:connected\n".into()
            }
            ("nmcli", ["device", "disconnect", "wlan0"]) => String::new(),
            ("nmcli", ["radio", "wifi", "off"]) => String::new(),
            ("powerprofilesctl", ["get"]) => "balanced\n".into(),
            ("powerprofilesctl", ["set", "performance"]) => String::new(),
            ("bluetoothctl", ["show"]) => "Powered: yes\n".into(),
            ("bluetoothctl", ["devices"]) => {
                "Device AA:BB:CC:DD:EE:FF Headphones\nDevice 11:22:33:44:55:66 Mouse\n".into()
            }
            ("bluetoothctl", ["devices", "Connected"]) => {
                "Device AA:BB:CC:DD:EE:FF Headphones\n".into()
            }
            ("bluetoothctl", ["power", "off"]) => String::new(),
            ("bluetoothctl", ["connect", _]) => String::new(),
            ("bluetoothctl", ["disconnect", _]) => String::new(),
            ("bluetoothctl", ["pair", _]) => String::new(),
            ("nmcli", ["device", "wifi", "connect", _]) => String::new(),
            ("brightnessctl", ["-m"]) => "intel_backlight,backlight,600,1000,60%\n".into(),
            ("brightnessctl", ["set", "45%"]) => String::new(),
            ("brightnessctl", ["-d", "*kbd_backlight", "set", "30%"]) => String::new(),
            ("brightnessctl", ["-m", "-d", "*kbd_backlight"]) => {
                "kbd_backlight,leds,20,100,20%\n".into()
            }
            _ => {
                return Err(ServiceError::Unavailable(format!(
                    "unexpected {program} {args:?}"
                )))
            }
        })
    });

    let audio = WpctlAudio::new(runner.clone());
    assert_eq!(
        pollster::block_on(audio.output()).unwrap(),
        AudioStatus {
            volume_percent: 50,
            muted: true
        }
    );
    pollster::block_on(audio.set_output_volume(50)).unwrap();
    assert!(matches!(
        pollster::block_on(audio.set_output_volume(101)),
        Err(ServiceError::InvalidArgument(_))
    ));
    pollster::block_on(audio.set_output_muted(true)).unwrap();

    let wifi = NmcliWifi::new(runner.clone());
    assert!(pollster::block_on(wifi.radio_enabled()).unwrap());
    assert_eq!(pollster::block_on(wifi.scan()).unwrap()[0].ssid, "Home");
    pollster::block_on(wifi.connect("Home", Some("secret"))).unwrap();
    assert!(matches!(
        pollster::block_on(wifi.connect("-bad", None)),
        Err(ServiceError::InvalidArgument(_))
    ));
    pollster::block_on(wifi.disconnect()).unwrap();
    pollster::block_on(wifi.set_radio(false)).unwrap();

    let network = NetworkManagerService::new(runner.clone());
    let status = pollster::block_on(network.status()).unwrap().unwrap();
    assert_eq!(status.kind, NetworkKind::Wifi);
    assert_eq!(status.signal, 81);

    let power = PowerProfilesService::new(runner.clone());
    assert_eq!(
        pollster::block_on(power.active()).unwrap(),
        PowerProfile::Balanced
    );
    pollster::block_on(power.set(PowerProfile::Performance)).unwrap();

    let bt = BluetoothctlService::new(runner.clone());
    let status = pollster::block_on(bt.status()).unwrap();
    assert!(status.powered);
    assert_eq!(status.connected, 1);
    let devices = pollster::block_on(bt.devices(false)).unwrap();
    assert_eq!(devices[0].name, "Headphones");
    assert!(devices[0].connected);
    assert!(matches!(
        pollster::block_on(bt.connect("not-a-mac")),
        Err(ServiceError::InvalidArgument(_))
    ));
    pollster::block_on(bt.connect("AA:BB:CC:DD:EE:FF")).unwrap();
    pollster::block_on(bt.disconnect("AA:BB:CC:DD:EE:FF")).unwrap();
    pollster::block_on(bt.pair("AA:BB:CC:DD:EE:FF")).unwrap();
    pollster::block_on(bt.set_power(false)).unwrap();

    let brightness = SysfsBrightness::new("/nonexistent-systematics-backlight", runner.clone());
    let status = pollster::block_on(brightness.status()).unwrap();
    assert_eq!(status.display_percent, 60);
    pollster::block_on(brightness.set_display(45)).unwrap();
    pollster::block_on(brightness.set_keyboard(30)).unwrap();

    let calls = log.lock().unwrap();
    assert!(calls.contains(&"wpctl set-volume @DEFAULT_AUDIO_SINK@ 50%".to_owned()));
    assert!(calls.contains(&"nmcli device wifi connect Home password secret".to_owned()));
    assert!(calls.contains(&"powerprofilesctl set performance".to_owned()));
    assert!(calls.contains(&"bluetoothctl connect AA:BB:CC:DD:EE:FF".to_owned()));
    assert!(calls.contains(&"brightnessctl set 45%".to_owned()));
}

#[test]
fn brightness_sysfs_fixture_and_brightnessctl_parser() {
    let (root, _dir) = sysfs_fixture(
        "backlight",
        "intel_backlight",
        &[("brightness", "500\n"), ("max_brightness", "1000\n")],
    );
    let service = SysfsBrightness::new(&root, closure_runner(|_, _| Ok(String::new())));
    let status = pollster::block_on(service.status()).unwrap();
    assert_eq!(status.display_percent, 50);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(
        parse_brightnessctl("intel,backlight,250,1000,25%"),
        Some(25)
    );
    assert_eq!(parse_brightnessctl("intel,backlight,250,1000"), Some(25));
    assert_eq!(
        parse_power_profile("  \n* performance:\n"),
        Some(PowerProfile::Performance)
    );
    assert_eq!(
        PowerProfile::parse("power_saver"),
        Some(PowerProfile::PowerSaver)
    );
}

#[test]
fn spawn_detached_runs_and_reaps_off_caller_thread() {
    use std::time::{Duration, Instant};
    let root = std::env::temp_dir().join(format!("systematics-detached-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let pid_path = root.join("pid");
    let done_path = root.join("done");
    let pid_arg = pid_path.to_string_lossy().into_owned();
    let done_arg = done_path.to_string_lossy().into_owned();
    let started = Instant::now();
    let queued = crate::runner::spawn_detached(
        "sh",
        &[
            "-c",
            "printf '%s' \"$$\" > \"$1\"; sleep 0.15; printf done > \"$2\"",
            "sh",
            &pid_arg,
            &done_arg,
        ],
    );
    assert!(queued);
    assert!(
        started.elapsed() < Duration::from_millis(120),
        "spawn_detached must return before fork/exec/wait finish"
    );
    assert!(!crate::runner::spawn_detached("", &[]));

    let deadline = Instant::now() + Duration::from_secs(3);
    while std::fs::read_to_string(&done_path).ok().as_deref() != Some("done")
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::read_to_string(&done_path).unwrap(), "done");
    let pid: u32 = std::fs::read_to_string(&pid_path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let proc_path = std::path::PathBuf::from(format!("/proc/{pid}"));
    let deadline = Instant::now() + Duration::from_secs(2);
    while proc_path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!proc_path.exists(), "detached child must be reaped");
    let _ = std::fs::remove_dir_all(&root);
}
