use super::*;
use config::{Config, GuidPool};
use model::{Alarm::*, Kind::*, Monitor, Power, Reading, Source};
use serde_json::json;

struct Settings(PathBuf);
impl Settings {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("traymon-{}-{name}.json", std::process::id())))
    }
    fn open(&self) -> Config {
        Config::open(self.0.clone())
    }
    fn write(&self, data: &str) {
        std::fs::write(&self.0, data).unwrap();
    }
}
impl Drop for Settings {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn update(m: &mut Monitor, c: &mut Config, at: u64, row: Reading) {
    m.apply(
        row.kind.source(),
        vec![row],
        at,
        "2026-01-02 12:00:00+03:00",
        c,
    );
    m.finish(at, 2000, "2026-01-02 12:00:00+03:00", c, &[]);
}

#[test]
fn shared_hysteresis_drives_summary_and_suppresses_duplicate_alerts() {
    let path = Settings::new("hysteresis");
    path.write(r#"{"Icons":{"cpu":{"NotifyOnCritical":true},"worst":{"NotifyOnCritical":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    for (i, (v, level)) in [
        (85., Critical),
        (82.9, Critical),
        (85., Critical),
        (82., Warning),
        (69., Warning),
        (67., Normal),
    ]
    .into_iter()
    .enumerate()
    {
        update(
            &mut m,
            &mut c,
            i as u64 * 2000,
            Reading::new(Cpu, "", Some(v)),
        );
        assert_eq!(m.slot("cpu").unwrap().level, level);
        assert_eq!(m.slot("worst").unwrap().level, level);
    }
    assert_eq!(m.events.len(), 1);
    c.doc["Icons"]["cpu"]["Alerts"] = false.into();
    update(&mut m, &mut c, 15000, Reading::new(Cpu, "", Some(100.)));
    assert_eq!(m.slot("cpu").unwrap().level, Normal);
    assert_eq!(m.slot("worst").unwrap().level, Dead);
}
#[test]
fn allocation_uses_source_identity_and_reserves_live_owners() {
    let path = Settings::new("pool");
    let mut c = path.open();
    let mut pool = GuidPool::default();
    for (i, k) in ["a", "b", "c", "d"].into_iter().enumerate() {
        assert_eq!(pool.assign(&mut c, Disk, k), Some(0x11 + i as u8));
    }
    assert_eq!(pool.assign(&mut c, Disk, "overflow"), None);
    c.save(false).unwrap();
    let mut c = path.open();
    let mut pool = GuidPool::default();
    assert_eq!(pool.remember(&c, Disk, "a"), Some(0x11));
    assert_eq!(pool.assign(&mut c, Disk, "new"), Some(0x12));
    assert_eq!(pool.assign(&mut c, Disk, "d"), Some(0x14));
    assert!(c.doc["Slots"]["disk"]["b"].is_null());
    let mut ids = std::collections::BTreeSet::new();
    for k in model::KINDS {
        for &i in k.pool() {
            assert!(ids.insert(i));
        }
    }
    assert_eq!(
        model::Kind::split("disk.raid.device"),
        Some((Raid, "device"))
    );
    assert_eq!(model::Kind::split("fan.gpu.123"), Some((GpuFan, "123")));
}
#[test]
fn config_preserves_external_edits_and_rejects_partial_file() {
    let file = Settings::new("edits");
    let mut c = file.open();
    assert!(c.first);
    c.change("cpu", &[("Enabled", true.into())]).unwrap();
    file.write(r#"{"TickMs": "#);
    assert!(c.change("cpu", &[("Enabled", false.into())]).is_err());
    assert_eq!(std::fs::read_to_string(&file.0).unwrap(), r#"{"TickMs": "#);
    file.write("\u{feff}{/*manual*/\"TickMs\":5000,\"Icons\":{\"ram\":{\"Color\":\"#992233\"}},\"Custom\":5,}");
    c.change("cpu", &[("Enabled", false.into())]).unwrap();
    let c = file.open();
    assert_eq!(config::tick_ms(&c.doc), 5000);
    assert_eq!(c.doc["Icons"]["ram"]["Color"], "#992233");
    assert_eq!(c.doc["Icons"]["cpu"]["Enabled"], false);
    assert_eq!(c.doc["Custom"], 5);
    assert_eq!(config::tick_ms(&json!({"TickMs":100})), 2000);
    assert_eq!(config::tick_ms(&json!({"TickMs":61000})), 2000);
}
#[test]
fn required_slots_handle_sleep_and_admit_only_confirmed_restoration() {
    let path = Settings::new("sleep");
    path.write(r#"{"Icons":{"net.ethernet":{"Required":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    m.required(&mut c, 0);
    let present = || Reading::new(Net, "ethernet", Some(99.));
    m.apply(Source::Io, vec![], 0, "t", &mut c);
    update(&mut m, &mut c, 2000, present());
    assert!(m.events.is_empty());
    let day = 86400000;
    m.sleep(day);
    m.finish(day + 2000, 2000, "t", &mut c, &[]);
    let s = m.slot("net.ethernet").unwrap();
    assert!(s.waiting);
    assert_eq!(s.level, Critical);
    assert_eq!(m.slot("worst").unwrap().level, Critical);
    assert!(log::rows(&m, "t").contains(";stale;"));
    m.finish(day + 45000, 2000, "t", &mut c, &[]);
    assert_eq!(m.slot("net.ethernet").unwrap().level, Dead);
    assert!(log::rows(&m, "t").contains(";dead;"));
    update(&mut m, &mut c, day + 46000, present());
    assert_eq!(m.events.len(), 2);
}
#[test]
fn last_menu_carrier_keeps_its_guid_on_expiry() {
    let path = Settings::new("carrier");
    let mut c = path.open();
    let mut m = Monitor::default();
    update(&mut m, &mut c, 0, Reading::new(Volume, "D:", Some(0.)));
    m.apply(Source::Io, vec![], 6000, "t", &mut c);
    m.finish(86400001, 2000, "t", &mut c, &[0x31]);
    assert!(m.slot("vol.D:").is_some());
    m.finish(86400002, 2000, "t", &mut c, &[0x31, 0x0a]);
    assert!(m.slot("vol.D:").is_none());
    assert!(c.doc["Slots"]["vol"]["D:"].is_null());
}
#[test]
fn charge_unknown_power_and_independent_ups_conditions() {
    let path = Settings::new("power");
    let mut c = path.open();
    let mut m = Monitor::default();
    for (i, battery) in [None, Some(false), Some(true)].into_iter().enumerate() {
        let mut b = Reading::new(Battery, "", Some(5.));
        b.power = Some(Power {
            battery,
            ..Default::default()
        });
        update(&mut m, &mut c, 1000 * i as u64, b);
        assert_eq!(
            m.slot("battery").unwrap().level,
            if battery == Some(false) {
                Normal
            } else {
                Critical
            }
        );
    }
    for (i, (status, minutes, level)) in [
        (3, 30., Critical),
        (1, 30., Critical),
        (15, 30., Normal),
        (13, 30., Warning),
        (2, 4.9, Critical),
        (2, 5.2, Critical),
        (2, 5.5, Normal),
    ]
    .into_iter()
    .enumerate()
    {
        let r = ups::reading([
            Some(98),
            Some((minutes * 6000.) as u32),
            Some(status),
            None,
            None,
        ])
        .unwrap();
        update(&mut m, &mut c, 3000 + i as u64 * 30000, r);
        assert_eq!(m.slot("ups").unwrap().level, level);
    }
    let no_charge = ups::reading([None, None, Some(3), None, None]).unwrap();
    update(&mut m, &mut c, 300000, no_charge);
    assert_eq!(m.slot("ups").unwrap().level, Critical);
    assert_eq!(m.slot("ups").unwrap().text(), "—");
}
#[test]
fn fan_rpm_and_duty_do_not_mix() {
    let path = Settings::new("tach");
    let mut c = path.open();
    let mut m = Monitor::default();
    let duty = || {
        let mut r = Reading::new(GpuFan, "key", Some(0.));
        r.duty_only = true;
        r
    };
    update(&mut m, &mut c, 0, duty());
    assert_eq!(m.slot("fan.gpu.key").unwrap().level, Normal);
    assert!(log::rows(&m, "t").contains(";duty.fan.gpu.key;"));
    update(&mut m, &mut c, 4000, Reading::new(GpuFan, "key", Some(0.)));
    assert_eq!(m.slot("fan.gpu.key").unwrap().level, Critical);
    update(&mut m, &mut c, 8000, duty());
    assert_eq!(m.slot("fan.gpu.key").unwrap().level, Dead);
}
#[test]
fn disk_layout_keys_and_missing_wear() {
    let mut buf = [0; 40];
    buf[4] = 40;
    buf[12] = 1;
    buf[8] = 90;
    buf[10] = 80;
    buf[26] = 47;
    assert_eq!(hardware::temperature(&buf), Some((47., Some((80., 90.)))));
    for i in 0..40 {
        assert_eq!(hardware::temperature(&buf[..i]), None);
    }
    buf[4] = 52;
    assert_eq!(hardware::temperature(&buf), None);
    let drive = |serial: &str| {
        let mut d = Reading::new(Disk, serial, Some(50.));
        d.label = "Drive".into();
        d
    };
    let mut disks = vec![drive("123"), drive("123")];
    let extra = json!([{"Name":"Drive","WearPercent":97}]);
    hardware::merge(&mut disks, &extra);
    assert_eq!(disks[0].key, "Drive@unknown#1");
    assert_eq!(disks[1].key, "Drive@unknown#2");
    assert_eq!(disks[0].health, [None; 2]);
    let path = Settings::new("wear");
    let mut c = path.open();
    let mut m = Monitor::default();
    let mut disks = vec![drive("123")];
    hardware::merge(&mut disks, &extra);
    update(&mut m, &mut c, 0, disks.pop().unwrap());
    assert_eq!(m.slot("disk.Drive@123").unwrap().level, Critical);
    let mut disks = vec![drive("123")];
    hardware::merge(&mut disks, &json!([]));
    update(&mut m, &mut c, 62000, disks.pop().unwrap());
    assert_eq!(m.slot("disk.Drive@123").unwrap().level, Critical);
}
#[test]
fn network_link_filter_speed_and_fullduplex() {
    let cfg = json!({"Include":["virtual one"],"Bandwidth":{"ethernet":900.,"ethernet 3":1000.}});
    assert!(perf::physical(&cfg, "Virtual One"));
    assert!(!perf::physical(&cfg, "Virtual Two"));
    assert!(perf::network(&cfg, "Ethernet 3", 0., 0., 0.).is_none());
    let row = perf::network(&cfg, "Ethernet 3", 450., 450., 800.).unwrap();
    assert_eq!(row.value, Some(900.));
    assert_eq!(row.severity, Some(45.));
    assert_eq!(
        perf::network(&cfg, "Other", 2., 0., 0.).unwrap().severity,
        None
    );
}
#[test]
fn thresholds_validate_and_invert_before_storage() {
    use menu::Edit::*;
    assert!(panel::thresholds(Cpu, Limits, "NaN", "80").is_none());
    assert!(panel::thresholds(Cpu, Limits, "90", "80").is_none());
    assert!(panel::thresholds(Ups, Limits, "20", "30").is_none());
    let v = panel::thresholds(Ups, Limits, "50,5", "25").unwrap();
    assert_eq!(v[0].1, 49.5);
    assert_eq!(v[1].1, 75.);
    assert!(panel::thresholds(Free, Gigabytes, "20", "30").is_none());
    assert!(panel::thresholds(Free, Gigabytes, "", "15").is_some());
}
#[test]
fn free_space_hysteresis_and_units() {
    let path = Settings::new("gb");
    path.write(r#"{"Icons":{"free.X:":{"CritGb":10}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    for (i, (gb, level)) in [
        (9.9, Critical),
        (10.1, Critical),
        (11., Critical),
        (11.1, Normal),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = Reading::new(Free, "X:", Some(gb));
        r.severity = Some(5.);
        update(&mut m, &mut c, i as u64 * 10000, r);
        assert_eq!(m.slot("free.X:").unwrap().level, level);
    }
    for (k, v, text) in [
        (Cpu, 50.5, "51"),
        (Free, 0.12, "<1"),
        (Free, 2048., "2.0"),
        (Net, 9999.5, "10.0"),
        (Uptime, 120., "5д"),
        (Uptime, 24000., "999+"),
        (Fan, 586., "0.6"),
    ] {
        assert_eq!(k.icon_text(Some(v), false), text);
    }
}
#[test]
fn csv_escapes_names_and_uses_actual_level() {
    let path = Settings::new("csv");
    let mut c = path.open();
    let mut m = Monitor::default();
    let mut row = Reading::new(Net, "x;\"y", Some(102.));
    row.severity = None;
    update(&mut m, &mut c, 1000, row);
    let rows = log::rows(&m, "t");
    assert!(rows.contains("t;\"net.x;\"\"y\";102.000;Мбит/с;;ok;"));
    assert!(rows.contains("+03:00;0"));
}

#[test]
fn settings_interoperate_with_mixed_case_and_old_disabled_alarms() {
    let path = Settings::new("legacy");
    path.write(r#"{"tickms":4000,"icons":{"net.AdapterX":{"warn":1000000000,"crit":1000000000,"enabled":false}},"sensors":{"usesensordriver":false}}"#);
    let cfg = path.open();
    assert_eq!(config::tick_ms(&cfg.doc), 4000);
    assert_eq!(cfg.doc["Sensors"]["UseSensorDriver"], false);
    assert_eq!(cfg.doc["Icons"]["net.AdapterX"]["Alerts"], false);
    assert_eq!(cfg.doc["Icons"]["net.AdapterX"]["Enabled"], false);
}

#[test]
fn release_survives_reload_without_removing_a_concurrent_assignment() {
    let path = Settings::new("released");
    let mut c = path.open();
    let mut pool = GuidPool::default();
    pool.assign(&mut c, Net, "x");
    pool.assign(&mut c, Net, "y");
    c.save(false).unwrap();
    c.release(Net, "x");
    c.release(Net, "y");
    let mut external = path.open();
    external.doc["Slots"]["net"]["y"] = format!("{}52", config::GUID_PREFIX).into();
    external.save(true).unwrap();
    assert!(c.poll().unwrap());
    assert!(c.doc["Slots"]["net"]["x"].is_null());
    assert_eq!(
        c.doc["Slots"]["net"]["y"],
        format!("{}52", config::GUID_PREFIX)
    );
}

#[test]
fn thresholds_on_reload_update_both_the_icon_and_summary() {
    let path = Settings::new("reload");
    let mut c = path.open();
    let mut m = Monitor::default();
    update(&mut m, &mut c, 1000, Reading::new(Cpu, "", Some(65.)));
    assert_eq!(m.slot("worst").unwrap().level, Normal);
    c.doc["Icons"]["cpu"] = json!({"Warn":50,"Crit":60});
    m.reload(&mut c);
    m.finish(1200, 2000, "t", &mut c, &[]);
    assert_eq!(m.slot("cpu").unwrap().level, Critical);
    assert_eq!(m.slot("worst").unwrap().level, Critical);
    assert!(log::rows(&m, "t").contains("t;cpu;65.000;%;65.0;ok;"));
}

#[test]
#[ignore = "Win32 controls and PDH initialization require an interactive Windows session"]
fn native_panels_share_values_and_public_output_excludes_private_data() {
    use panel::{Panel, View};
    use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
    let class = wide(panel::CLASS);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(app::window_proc),
        lpszClassName: class.as_ptr(),
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        ..Default::default()
    };
    assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
    let path = Settings::new("panels");
    path.write(r#"{"Icons":{"disk.Hidden@DeviceKey":{"Label":"PrivateLabel","Enabled":true}}}"#);
    let mut engine = engine::Engine::new(true, false);
    engine.cfg = path.open();
    let tray = tray::Tray::new(null_mut(), true);
    let mut d = Reading::new(Disk, "Hidden@DeviceKey", Some(46.));
    d.detail = "DiagnosticOnly".to_owned();
    update(&mut engine.monitor, &mut engine.cfg, 1000, d);
    let read = |panel: &Panel| {
        let mut b = [0; 4096];
        let n = unsafe { GetDlgItemTextW(panel.window, 100, b.as_mut_ptr(), 4096) };
        String::from_utf16_lossy(&b[..n as usize])
    };
    {
        let p = Panel::open(View::Summary, &engine, &tray).unwrap();
        assert!(read(&p).contains("PrivateLabel"));
        assert!(read(&p).contains("DiagnosticOnly"));
    }
    {
        let mut p = Panel::open(View::Diagnostics, &engine, &tray).unwrap();
        assert!(read(&p).contains("DeviceKey"));
        p.command(12, &mut engine, &tray);
        let text = read(&p);
        assert!(text.contains("46.00"));
        for token in ["Hidden", "PrivateLabel", "DeviceKey", "DiagnosticOnly"] {
            assert!(!text.contains(token));
        }
    }
    {
        let mut p = Panel::open(
            View::Change("disk.Hidden@DeviceKey".into(), menu::Edit::Limits),
            &engine,
            &tray,
        )
        .unwrap();
        unsafe {
            SetDlgItemTextW(p.window, 100, wide("55,5").as_ptr());
            SetDlgItemTextW(p.window, 101, wide("65").as_ptr());
        }
        assert!(p.command(1, &mut engine, &tray));
        assert_eq!(
            path.open().doc["Icons"]["disk.Hidden@DeviceKey"]["Warn"],
            55.5
        );
    }
    assert_ne!(unsafe { UnregisterClassW(class.as_ptr(), wc.hInstance) }, 0);
}
