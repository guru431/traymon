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
fn edits_keep_the_other_gigabyte_threshold_after_an_external_change() {
    let path = Settings::new("edited_space");
    let id = "free.C:";
    path.write(r#"{"Icons":{"free.C:":{"CritGb":10}}}"#);
    let mut c = path.open();
    path.write(r#"{"Icons":{"free.C:":{"CritGb":20}}}"#);
    assert!(c.change(id, &[("WarnGb", json!(15))]).is_err());
    assert_eq!(c.doc["Icons"][id], json!({"CritGb":20}));
    assert_eq!(path.open().doc, c.doc);
}

#[test]
fn unknown_bandwidth_is_a_live_answer_across_sleep_and_loss() {
    let example = &parity()["outage"];
    let gap = example["gap"].as_u64().unwrap();
    let path = Settings::new("unknown-link");
    path.write(r#"{"Icons":{"net.a":{"Required":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    let link = || {
        let mut row = Reading::new(Net, "a", Some(1.));
        row.severity = None;
        row
    };
    update(&mut m, &mut c, 0, link());
    let initial = m.slot("net.a").unwrap().level;
    m.apply(Source::Io, vec![], 6000, "t", &mut c);
    m.finish(6000, 2000, "t", &mut c, &[]);
    m.sleep(gap, 6000 + gap);
    assert!(!m.slot("net.a").unwrap().waiting);
    let absent = m.slot("net.a").unwrap().level;
    update(&mut m, &mut c, 8000 + gap, link());
    let restored = m.slot("net.a").unwrap().level;
    assert_eq!(
        example["levels"],
        json!([initial as i8, absent as i8, restored as i8])
    );
    assert_eq!(example["events"], m.events.len());
    assert_eq!(
        m.events.iter().map(|e| e.tag).collect::<Vec<_>>(),
        ["source-lost", "source-returned"]
    );
}

#[test]
fn missing_required_disk_never_evicts_a_saved_owner() {
    let path = Settings::new("full-required");
    path.write(r#"{"Icons":{"disk.missing@0":{"Required":true}}}"#);
    let mut c = path.open();
    let mut pool = GuidPool::default();
    for key in ["a@1", "b@2", "c@3", "d@4"] {
        pool.assign(&mut c, Disk, key);
    }
    let saved = c.doc["Slots"].clone();
    let mut m = Monitor::default();
    m.required(&mut c, 0);
    assert!(m.slot("disk.missing@0").unwrap().suffix.is_none());
    m.apply(Source::Disk, vec![], 0, "t", &mut c);
    assert_eq!(c.doc["Slots"], saved);
    update(&mut m, &mut c, 1, Reading::new(Disk, "a@1", Some(50.)));
    assert_eq!(m.slot("disk.a@1").unwrap().suffix, Some(0x11));
    assert_eq!(c.doc["Slots"], saved);
}

fn parity() -> serde_json::Value {
    serde_json::from_str(include_str!("../../tests/parity/cases.json")).unwrap()
}

#[test]
fn shared_guid_pools_thresholds_and_format() {
    let f = parity();
    assert_eq!(f["prefix"], config::GUID_PREFIX);
    assert_eq!(f["icons"].as_object().unwrap().len(), model::KINDS.len());
    for kind in model::KINDS {
        let suffixes = kind
            .pool()
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(f["icons"][kind.id()][1], suffixes);
    }
    let mut level = Unknown;
    for row in f["alarm"].as_array().unwrap() {
        level = level.level_of(row[0].as_f64(), Cpu.defaults(), true);
        assert_eq!(row[1], level as i8);
    }
    for row in f["scale"].as_array().unwrap() {
        assert_eq!(
            row[1].as_f64().unwrap(),
            model::Alarm::score(row[0].as_f64().unwrap(), Cpu.defaults())
        );
    }
    for row in f["format"].as_array().unwrap() {
        let kind = model::KINDS.into_iter().find(|k| row[0] == k.id()).unwrap();
        assert_eq!(row[2], kind.icon_text(row[1].as_f64(), false));
    }
    let path = Settings::new("shared-free");
    path.write(r#"{"Icons":{"free.C:":{"WarnGb":20,"CritGb":10}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    for (i, row) in f["free"].as_array().unwrap().iter().enumerate() {
        let mut reading = Reading::new(Free, "C:", row[0].as_f64());
        reading.severity = reading.value.map(|gb| 100. - gb * 2.5);
        update(&mut m, &mut c, i as u64 * 2000, reading);
        assert_eq!(row[1], m.slot("free.C:").unwrap().level as i8);
    }
}

#[test]
fn shared_disks_and_network() {
    let f = parity();
    for row in f["temperatures"].as_array().unwrap() {
        let mut bytes = [0; 40];
        bytes[4] = 40;
        bytes[12] = 1;
        bytes[26..28].copy_from_slice(&(row[0].as_i64().unwrap() as i16).to_le_bytes());
        bytes[10] = row[1].as_u64().unwrap() as u8;
        bytes[8] = row[2].as_u64().unwrap() as u8;
        assert_eq!(
            hardware::temperature(&bytes),
            row[3].as_f64().map(|t| (
                t,
                Some((row[1].as_f64().unwrap(), row[2].as_f64().unwrap()))
            ))
        );
    }
    let rows = f["disks"].as_array().unwrap();
    let mut disks = rows
        .iter()
        .map(|r| {
            let mut d = Reading::new(Disk, r[1].as_str().unwrap(), Some(40.));
            d.label = r[0].as_str().unwrap().into();
            d
        })
        .collect();
    hardware::merge(&mut disks, &f["library"]);
    assert_eq!(disks[0].health[0], Some(true));
    assert_eq!(disks.len(), rows.len());
    for (d, row) in disks.iter().zip(rows) {
        assert_eq!(row[2], d.key);
    }
    let mut net = perf::Network::new(&f["network"]);
    for row in f["adapters"].as_array().unwrap() {
        let id = row[0].as_str().unwrap();
        assert_eq!(row[1], net.physical(id));
        let link = perf::network(&f["network"], id, 1., 0., 0.).unwrap();
        assert_eq!(link.severity, row[2].as_f64().map(|v| 100. / v));
    }
}

#[test]
fn shared_powernet_states_and_settings() {
    let f = parity();
    for code in 1..=20 {
        let power = ups::reading([Some(98), None, Some(code), None, None])
            .unwrap()
            .power
            .unwrap();
        let listed = |name: &str| f[name].as_array().unwrap().contains(&json!(code));
        assert_eq!(power.battery, f["battery"][code as usize - 1].as_bool());
        assert_eq!(
            power.bypass,
            (2..=17).contains(&code).then(|| listed("bypass"))
        );
        assert_eq!(power.degraded, listed("degraded"));
    }
    let path = Settings::new("shared-settings");
    for sample in f["reject"].as_array().unwrap() {
        path.write(&sample.to_string());
        assert!(path.open().error, "{sample}");
    }
    path.write(&f["legacy"].to_string());
    let c = path.open();
    assert_eq!(config::tick_ms(&c.doc), 4000);
    assert_eq!(c.doc["Icons"]["cpu"]["Alerts"], false);
    path.write(&f["typos"].to_string());
    let mut c = path.open();
    assert!(!c.error && c.doc["Theme"].is_null());
    for field in ["Color", "Ink", "Stall"] {
        assert!(c.doc["Icons"]["cpu"][field].is_null());
    }
    assert_eq!(c.notes.len(), 4);
    c.save(false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path.0).unwrap(),
        f["typos"].to_string()
    );
}

#[test]
fn application_paths_require_an_absolute_executable_with_a_parent() {
    assert!(executable_folder(Err(std::io::ErrorKind::NotFound.into())).is_none());
    assert!(executable_folder(Ok("TrayMonR.exe".into())).is_none());
    assert!(executable_folder(Ok(r"C:\".into())).is_none());
    assert_eq!(
        executable_folder(Ok(r"C:\Example\TrayMonR.exe".into())),
        Some(PathBuf::from(r"C:\Example"))
    );
}

#[test]
fn a_threshold_edit_neither_enables_paused_alerts_nor_overwrites_the_other_threshold() {
    let path = Settings::new("edited_threshold");
    path.write(r#"{"Icons":{"cpu":{"Alerts":false,"Crit":80}}}"#);
    let mut c = path.open();
    path.write(r#"{"Icons":{"cpu":{"Alerts":false,"Crit":76}}}"#);
    assert!(
        c.commit_checked("cpu", &[("Warn", json!(79))], false, Some(Cpu.defaults()))
            .is_err()
    );
    c.commit_checked("cpu", &[("Warn", json!(65))], false, Some(Cpu.defaults()))
        .unwrap();
    let c = path.open();
    assert_eq!(
        c.doc["Icons"]["cpu"],
        json!({"Warn":65,"Crit":76,"Alerts":false})
    );
}
#[test]
fn incompatible_local_assignments_lose_to_restored_settings() {
    let path = Settings::new("rebind");
    path.write("{");
    let mut c = path.open();
    let mut m = Monitor::default();
    update(&mut m, &mut c, 0, Reading::new(Net, "first", Some(1.)));
    let guid = format!("{}08", config::GUID_PREFIX).to_uppercase();
    path.write(&json!({"Icons":{},"Slots":{"net":{"second":guid}}}).to_string());
    assert!(c.poll().unwrap());
    assert!(c.doc["Slots"]["net"]["first"].is_null());
    m.reload(&mut c);
    assert_eq!(m.slot("net.first").unwrap().suffix, Some(0x51));
}
#[test]
fn long_network_name_leaves_space_for_direction_and_link_in_tray() {
    let path = Settings::new("network_tip");
    let mut c = path.open();
    let mut m = Monitor::default();
    c.doc["Icons"]["net.LAN"] = json!({"Label":"я".repeat(200)});
    let row = perf::network(&json!({}), "LAN", 700., 200., 10000.).unwrap();
    update(&mut m, &mut c, 0, row);
    let s = m.slot("net.LAN").unwrap();
    assert!(
        s.tip(&c, 0)
            .chars()
            .take(127)
            .collect::<String>()
            .contains("от 10000 Мбит/с")
    );
    m.no_link.insert("LAN".into());
    m.apply(Source::Io, vec![], 6000, "t", &mut c);
    assert!(m.slot("net.LAN").unwrap().reason.contains("линка"));
    m.no_link.clear();
    m.apply(Source::Io, vec![], 12000, "t", &mut c);
    assert!(m.slot("net.LAN").unwrap().reason.contains("пропал"));
}
#[test]
fn no_menu_carrier_in_config_restores_and_persists_a_single_icon() {
    let path = Settings::new("nothing");
    path.write(r#"{"Icons":{"cpu":{"Enabled":false},"worst":{"Enabled":false}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    update(&mut m, &mut c, 0, Reading::new(Cpu, "", Some(17.)));
    c.save(false).unwrap();
    assert!(m.ensured.take().is_some());
    let mut c = path.open();
    assert!(m.slot("cpu").unwrap().enabled(&c));
    assert!(!m.slot("worst").unwrap().enabled(&c));
    m.finish(2000, 2000, "t", &mut c, &[1]);
    assert!(m.ensured.is_none());
}
#[test]
fn startup_alone_sets_aside_bad_file_and_preserves_backup() {
    let path = Settings::new("repair");
    let backup = path.0.with_extension("json.bad");
    path.write("{bad");
    assert!(path.open().error && !backup.exists());
    let mut c = Config::startup(path.0.clone());
    assert!(c.error && c.moved_bad && !path.0.exists());
    c.save(true).unwrap();
    path.write("{truncated");
    let mut c = Config::startup(path.0.clone());
    assert!(c.error && !c.moved_bad && path.0.exists());
    assert!(c.commit("ram", &[("Enabled", false.into())], true).is_err());
    assert_eq!(c.doc["Icons"]["ram"]["Enabled"], false);
    assert!(c.save(false).is_err());
    assert_eq!(std::fs::read_to_string(&path.0).unwrap(), "{truncated");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{bad");
    std::fs::remove_file(backup).unwrap();
}
#[test]
fn missing_required_data_and_held_threshold_are_visible_in_summary() {
    let path = Settings::new("summary");
    path.write(r#"{"Icons":{"worst":{"Label":"Сервер"},"free.C:":{"Required":true},"cpu":{"Label":"Особо важный процессор"}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    m.required(&mut c, 0);
    update(&mut m, &mut c, 0, Reading::new(Cpu, "", Some(35.)));
    let worst = m.slot("worst").unwrap();
    assert_eq!(worst.text(), "?");
    assert!(worst.tip(&c, 0).starts_with("Сервер"));
    assert!(worst.tip(&c, 0).contains("Нет данных"));
    update(&mut m, &mut c, 2000, Reading::new(Cpu, "", Some(85.)));
    update(&mut m, &mut c, 4000, Reading::new(Cpu, "", Some(83.)));
    assert_eq!(m.slot("worst").unwrap().level, Critical);
    assert!(m.slot("cpu").unwrap().release_hint(&c).contains("82.45"));
}
#[test]
fn simultaneous_ups_states_and_required_return_have_one_event_each() {
    let path = Settings::new("returned");
    path.write(r#"{"Icons":{"ups":{"Required":true},"worst":{"NotifyOnCritical":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    let battery = || ups::reading([None, None, Some(3), None, None]).unwrap();
    update(
        &mut m,
        &mut c,
        0,
        ups::reading([Some(20), None, Some(6), None, None]).unwrap(),
    );
    assert_eq!(m.events[0].level, Critical);
    assert!(m.events[0].text.contains("байпас"));
    m.apply(Source::Ups, vec![], 30000, "t", &mut c);
    m.finish(30000, 2000, "t", &mut c, &[]);
    update(&mut m, &mut c, 60000, battery());
    assert_eq!(
        m.events.iter().map(|e| e.tag).collect::<Vec<_>>(),
        ["ups-state", "source-lost", "source-returned"]
    );
    assert!(log::rows(&m, "t").contains(";ups;;%;100.0;ok;"));
    update(
        &mut m,
        &mut c,
        90000,
        ups::reading([Some(95), None, Some(11), None, None]).unwrap(),
    );
    assert_eq!(m.slot("ups").unwrap().level, Critical);
    assert!(
        m.slot("ups")
            .unwrap()
            .data
            .detail
            .contains("не подтверждён")
    );
    update(
        &mut m,
        &mut c,
        120000,
        ups::reading([Some(95), None, Some(2), None, None]).unwrap(),
    );
    assert_eq!(m.slot("ups").unwrap().level, Normal);
    assert_eq!(m.events.len(), 4);
}
#[test]
fn drive_limits_and_identity_survive_missing_nvme_data() {
    let path = Settings::new("nvme");
    path.write(r#"{"Icons":{"disk.NVMe X@S1":{"Crit":79}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    for (i, key) in ["s1", "s1", "s2"].into_iter().enumerate() {
        let mut disk = Reading::new(Disk, key, Some(74.));
        disk.label = "NVMe X".into();
        disk.limits = Some((80., 85.));
        let mut rows = vec![disk];
        let wear = if i == 0 {
            json!([{"Name":"x","WearPercent":97}])
        } else {
            json!([{"Name":"X","SparePercent":-1}])
        };
        hardware::merge(&mut rows, &wear);
        update(&mut m, &mut c, i as u64 * 62000, rows.pop().unwrap());
        if i == 1 {
            assert!(
                m.slot("disk.NVMe X@S1")
                    .unwrap()
                    .tip(&c, 62000)
                    .contains("2026-01-02")
            );
        }
        assert_eq!(
            m.slot("worst").unwrap().level,
            if i == 2 { Normal } else { Critical }
        );
    }
    assert!(c.doc["Icons"]["disk.NVMe X@S1"]["Crit"].is_null());
    assert!(!c.notes.is_empty());
}
#[test]
fn one_lost_card_and_fan_channel_pairing() {
    let mut reader = gpu::GpuReader::default();
    let a = || Reading::new(Gpu, "aaaaaaaa", Some(10.));
    let b = |value| Reading::new(Gpu, "bbbbbbbb", value);
    assert!(!reader.needs_restart(&[a(), b(Some(12.))], 0));
    for n in 1..=3 {
        assert_eq!(reader.needs_restart(&[a(), b(None)], 4000 * n), n == 3);
    }
    assert!(!reader.needs_restart(&[a(), b(Some(12.))], 16000));
    assert!(reader.needs_restart(&[a()], 20000));
    assert!(!reader.needs_restart(&[a()], 80000));
    assert!(!reader.needs_restart(&[a(), b(Some(12.))], 84000));
    assert!(reader.needs_restart(&[b(Some(12.))], 144000));
    assert_eq!(
        gpu::fan_summary(&[(Some(0), Some(0)), (Some(1300), Some(48))]),
        (Some(0), Some(48), false)
    );
    assert_eq!(
        gpu::fan_summary(&[(Some(0), Some(8)), (None, Some(35))]),
        (Some(0), Some(35), true)
    );
}
#[test]
fn required_volume_has_priority_and_overflow_can_still_raise_an_alarm() {
    let path = Settings::new("overflow");
    path.write(r#"{"Icons":{"free.Z:":{"Required":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    let rows = "ABCDEFGHZ"
        .chars()
        .map(|v| {
            let mut row = Reading::new(Free, &format!("{v}:"), Some(1.));
            row.severity = Some(if v == 'H' { 99. } else { 12. });
            row
        })
        .collect();
    m.apply(Source::Space, rows, 0, "t", &mut c);
    m.finish(0, 2000, "t", &mut c, &[]);
    assert!(m.slot("free.Z:").unwrap().suffix.is_some());
    assert!(m.slot("free.H:").unwrap().suffix.is_none());
    assert_eq!(m.slot("worst").unwrap().level, Critical);
}
#[test]
fn idle_summary_counts_unsubscribed_alarms_once_and_not_the_summary() {
    let path = Settings::new("locked");
    path.write(r#"{"Icons":{"cpu":{"Required":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    m.idle = true;
    update(&mut m, &mut c, 0, Reading::new(Cpu, "", Some(90.)));
    update(&mut m, &mut c, 2000, Reading::new(Cpu, "", Some(90.)));
    update(&mut m, &mut c, 4000, Reading::new(Cpu, "", None));
    assert_eq!((m.missed, m.lost), (1, 1));
    assert_eq!(m.events.len(), 1);
    assert_eq!(m.events[0].tag, "source-lost");
}
#[test]
fn auto_ink_maximizes_contrast_on_each_plate() {
    for k in model::KINDS {
        for state in [Normal, Warning, Critical, Dead] {
            let bg = tray::plate(state, k.color());
            let ratio = tray::contrast(bg, None);
            assert!(ratio >= 4.5);
            assert_eq!(
                ratio,
                tray::contrast(bg, Some(0)).max(tray::contrast(bg, Some(0xffffff)))
            );
        }
    }
}
#[test]
fn file_validation_keeps_good_values_and_explains_fallbacks() {
    let path = Settings::new("validation");
    path.write(
        r#"{"TickMs":400,"Ups":{"Port":-1},"Log":{"MaxMb":9000},
    "Tools":{"SmartctlScan":"--help"},"Icons":{
    "cpu":{"Crit":50,"Label":"Процессор"},"free.C:":{"WarnGb":10,"CritGb":20},
    "ram":{"Warn":1e400},"ups":{"Crit":120}}}"#,
    );
    let c = path.open();
    assert!(!c.error);
    assert_eq!(c.doc["Icons"]["cpu"]["Label"], "Процессор");
    assert!(c.doc["Icons"]["cpu"]["Crit"].is_null());
    assert!(c.doc["Icons"]["free.C:"]["CritGb"].is_null());
    assert!(c.doc["Icons"]["ram"]["Warn"].is_null());
    assert!(c.doc["Icons"]["ups"]["Crit"].is_null());
    assert_eq!(c.doc["Tools"]["SmartctlScan"], "--scan-open -d csmi");
    assert_eq!(c.doc["Ups"]["Port"], 161);
    assert_eq!(c.doc["Log"]["MaxMb"], 32);
    path.write(r#"{"Icons":{"ram":{"Warn":"NaN"}}}"#);
    assert!(path.open().error);
}
#[test]
fn summary_shows_uncertainty_without_repeating_a_network_alarm() {
    let path = Settings::new("unknown");
    path.write(
        r#"{"Icons":{"net.a":{"NotifyOnCritical":true},"worst":{"NotifyOnCritical":true}}}"#,
    );
    let mut c = path.open();
    let mut m = Monitor::default();
    update(&mut m, &mut c, 0, Reading::new(Cpu, "", Some(10.)));
    assert_eq!(m.slot("worst").unwrap().text(), "ок");
    for (i, pct) in [Some(95.), None, Some(95.)].into_iter().enumerate() {
        let mut row = Reading::new(Net, "a", Some(100.));
        row.severity = pct;
        update(&mut m, &mut c, i as u64 * 6000, row);
        if pct.is_none() {
            assert_eq!(m.slot("worst").unwrap().text(), "?");
        }
    }
    assert_eq!(m.events.len(), 1);
}
#[test]
fn stopped_empty_headers_and_legacy_keys_do_not_claim_positions() {
    let path = Settings::new("absent");
    path.write(r#"{"Icons":{"fan.Old":{"Required":true},"disk.raid.0":{"Required":true},"gpu.0":{"Required":true},"disk.A":{"Required":true}}}"#);
    let mut c = path.open();
    let mut m = Monitor::default();
    m.required(&mut c, 0);
    assert!(m.slots.is_empty());
    update(
        &mut m,
        &mut c,
        0,
        Reading::new(Fan, "chip/unused", Some(0.)),
    );
    assert!(m.slot("fan.chip/unused").is_none());
    update(
        &mut m,
        &mut c,
        6000,
        Reading::new(Fan, "chip/unused", Some(800.)),
    );
    update(
        &mut m,
        &mut c,
        12000,
        Reading::new(Fan, "chip/unused", Some(0.)),
    );
    assert_eq!(m.slot("fan.chip/unused").unwrap().level, Critical);
}
#[test]
fn ups_needs_a_number_or_problem_and_combines_state_changes() {
    let path = Settings::new("partial");
    let mut c = path.open();
    let mut m = Monitor::default();
    update(
        &mut m,
        &mut c,
        0,
        ups::reading([None, None, Some(2), None, Some(1)]).unwrap(),
    );
    assert_eq!(m.slot("ups").unwrap().level, Dead);
    update(
        &mut m,
        &mut c,
        30000,
        ups::reading([Some(98), None, Some(6), None, Some(2)]).unwrap(),
    );
    assert_eq!(m.events.len(), 1);
    assert!(m.events[0].text.contains("байпас") && m.events[0].text.contains("заменить"));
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
    m.sleep(day, day + 2000);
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
    c.doc["Icons"]["vol.D:"]["Enabled"] = true.into();
    c.doc["Icons"]["worst"]["Enabled"] = false.into();
    m.idle = true;
    m.finish(86400002, 30000, "t", &mut c, &[]);
    assert_eq!(m.slot("vol.D:").unwrap().suffix, Some(0x31));
    m.idle = false;
    c.doc["Icons"]["worst"]["Enabled"] = true.into();
    m.finish(86400002, 2000, "t", &mut c, &[0x31, 0x0a]);
    assert!(m.slot("vol.D:").is_none());
    assert!(c.doc["Slots"]["vol"]["D:"].is_null());
}
#[test]
fn inactive_fan_header_yields_its_saved_position_to_a_real_fan() {
    let path = Settings::new("headers");
    let mut c = path.open();
    let mut pool = GuidPool::default();
    let mut rows = vec![Reading::new(Fan, "chip/unused", Some(0.))];
    pool.assign(&mut c, Fan, "chip/unused");
    for i in 1..Fan.pool().len() {
        let key = format!("chip/{i}");
        pool.assign(&mut c, Fan, &key);
        rows.push(Reading::new(Fan, &key, Some(500.)));
    }
    rows.push(Reading::new(Fan, "chip/new", Some(500.)));
    let mut m = Monitor::default();
    m.apply(Source::Slow, rows, 1000, "t", &mut c);
    assert_eq!(m.slot("fan.chip/new").unwrap().suffix, Some(0x21));
    assert!(m.slot("fan.chip/unused").is_none());
    c.doc["Icons"]["fan.chip/new"]["Stall"] = "off".into();
    update(
        &mut m,
        &mut c,
        7000,
        Reading::new(Fan, "chip/new", Some(0.)),
    );
    let fan = m.slot("fan.chip/new").unwrap();
    assert_eq!(fan.severity, Some(0.));
    assert_eq!(fan.score(&c), None);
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
    let mut net = perf::Network::new(&cfg);
    assert!(net.physical("Virtual One"));
    assert!(!net.physical("Virtual Two"));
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
    let gb = panel::thresholds(Free, Gigabytes, "1000000", "500").unwrap();
    assert_eq!(gb, [("WarnGb", json!(1e6)), ("CritGb", json!(500.))]);
    assert!(panel::thresholds(Free, Gigabytes, "1000001", "500").is_none());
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
    assert!(rows.contains("+03:00;-2"));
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
    let blank = tray::sample(&mut None, "", Normal, 0, None, 16);
    assert!(!blank.is_null());
    unsafe { DestroyIcon(blank) };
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
        engine.monitor.slots[0].data.value = Some(91.);
        p.command(12, &mut engine, &tray);
        let text = read(&p);
        assert!(text.contains("46.00"));
        assert!(!text.contains("91.00 °C"));
        engine.monitor.slots[0].data.value = Some(46.);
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
    {
        let id = "disk.Hidden@DeviceKey";
        engine
            .cfg
            .change(
                id,
                &[
                    ("Color", json!("#ABCDEF")),
                    ("Ink", json!("light")),
                    ("Theme", json!("dark")),
                ],
            )
            .unwrap();
        let mut p = Panel::open(View::Appearance(id.into()), &engine, &tray).unwrap();
        check_themed_menu(p.window);
        use windows_sys::Win32::Graphics::Gdi::*;
        for i in 0..48 {
            let icon = p.send(200 + i, STM_GETICON, 0, 0) as HICON;
            let mut info = ICONINFO::default();
            let mut bmp = BITMAP::default();
            unsafe {
                assert_ne!(GetIconInfo(icon, &mut info), 0);
                GetObjectW(
                    info.hbmColor,
                    size_of::<BITMAP>() as i32,
                    (&mut bmp as *mut BITMAP).cast(),
                );
                DeleteObject(info.hbmColor);
                DeleteObject(info.hbmMask);
            }
            assert_eq!(bmp.bmWidth, [16, 24, 32][(i % 12 / 4) as usize]);
            assert_eq!(bmp.bmWidth, bmp.bmHeight);
        }
        p.command(23, &mut engine, &tray);
        assert!(p.command(2, &mut engine, &tray));
        assert_eq!(path.open().doc["Icons"][id]["Color"], "#ABCDEF");
        drop(p);
        let mut p = Panel::open(View::Appearance(id.into()), &engine, &tray).unwrap();
        p.command(23, &mut engine, &tray);
        engine
            .cfg
            .change(id, &[("Label", json!("Новая подпись"))])
            .unwrap();
        assert!(p.command(1, &mut engine, &tray));
        let cfg = path.open();
        assert_eq!(cfg.doc["Theme"], "dark");
        assert_eq!(cfg.doc["Icons"][id]["Warn"], 55.5);
        assert_eq!(cfg.doc["Icons"][id]["Label"], "Новая подпись");
        assert!(cfg.doc["Icons"][id]["Color"].is_null());
        assert!(cfg.doc["Icons"][id]["Ink"].is_null());
        let mut panel = Panel::open(View::Appearance(id.into()), &engine, &tray).unwrap();
        panel.send(21, CB_SETCURSEL, 1, 0);
        panel.command(21, &mut engine, &tray);
        assert!(panel.command(1, &mut engine, &tray));
        assert_eq!(path.open().doc["Theme"], "light");
    }
    {
        let mut p = Panel::open(View::Visibility, &engine, &tray).unwrap();
        let n = p.send(100, LB_GETCOUNT, 0, 0);
        assert_eq!(n, engine.monitor.slots.len() as isize);
        let msg = MSG {
            hwnd: unsafe { GetDlgItem(p.window, 100) },
            message: WM_KEYDOWN,
            wParam: 32,
            ..Default::default()
        };
        for enabled in [false, true] {
            let Some(Some(menu::Action::Toggle(id))) = p.visibility_input(&msg, &engine) else {
                panic!("visibility action")
            };
            assert_eq!(id, "disk.Hidden@DeviceKey");
            engine
                .cfg
                .change(&id, &[("Enabled", json!(enabled))])
                .unwrap();
            p.populate(&engine);
            assert_eq!(p.send(100, LB_GETCOUNT, 0, 0), n);
            assert_eq!(p.send(100, LB_GETCURSEL, 0, 0), 0);
        }
        let stamp = "2026-01-02 12:00:00+03:00";
        let mut duty = Reading::new(GpuFan, "demo", Some(65.));
        duty.duty_only = true;
        for (source, rows) in [
            (
                Source::Slow,
                vec![
                    Reading::new(Fan, "CPU", Some(1800.)),
                    Reading::new(Fan, "Case", Some(1280.)),
                ],
            ),
            (Source::Gpu, vec![duty]),
            (
                Source::Io,
                vec![
                    Reading::new(Net, "LAN", Some(11250.)),
                    Reading::new(Volume, "D:", Some(12288.)),
                ],
            ),
            (Source::Space, vec![Reading::new(Free, "D:", Some(2048.))]),
            (
                Source::Core,
                vec![
                    Reading::new(Uptime, "", Some(120.)),
                    Reading::new(Battery, "", None),
                ],
            ),
        ] {
            engine
                .monitor
                .apply(source, rows, 1000, stamp, &mut engine.cfg);
        }
        p.populate(&engine);
        let rows: Vec<_> = (0..p.send(100, LB_GETCOUNT, 0, 0) as usize)
            .map(|i| {
                let mut text = vec![0u16; p.send(100, LB_GETTEXTLEN, i, 0) as usize + 1];
                let len = p.send(100, LB_GETTEXT, i, text.as_mut_ptr() as isize);
                String::from_utf16_lossy(&text[..len as usize])
            })
            .collect();
        for expected in [
            "1800.00 об/мин",
            "1280.00 об/мин",
            "65.00 %",
            "11250.00 Мбит/с",
            "12288.00 МБ/с",
            "2048.00 ГБ",
            "120.00 ч",
            "Батарея    —",
        ] {
            assert!(
                rows.iter().any(|row| row.ends_with(expected)),
                "{expected}: {rows:?}"
            );
        }
        let id = "free.D:";
        engine
            .cfg
            .change(id, &[("WarnGb", json!(500.)), ("CritGb", json!(250.))])
            .unwrap();
        let mut editor = Panel::open(
            View::Change(id.into(), menu::Edit::Gigabytes),
            &engine,
            &tray,
        )
        .unwrap();
        assert_eq!(read(&editor), "500");
        unsafe { SetDlgItemTextW(editor.window, 101, wide("200").as_ptr()) };
        assert!(editor.command(1, &mut engine, &tray));
        let saved = path.open();
        assert_eq!(saved.doc["Icons"][id]["WarnGb"], 500.);
        assert_eq!(saved.doc["Icons"][id]["CritGb"], 200.);
        let p = Panel::open(View::Uninstall, &engine, &tray).unwrap();
        assert_eq!(p.send(panel::SETTINGS, BM_GETCHECK, 0, 0), 0);
        let mut p = Panel::open(View::Ranked, &engine, &tray).unwrap();
        assert!(read(&p).contains("По остроте состояния"));
        p.command(27, &mut engine, &tray);
        assert!(read(&p).contains("Диски"));
    }
    assert_ne!(unsafe { UnregisterClassW(class.as_ptr(), wc.hInstance) }, 0);
}

// Exercise the menu callbacks on a memory bitmap without opening a popup on the desktop.
fn check_themed_menu(window: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::{
        Graphics::Gdi::*,
        UI::{Controls::*, WindowsAndMessaging::*},
    };
    if !theme::begin_menu(window, Some("dark")) {
        return;
    } // Windows high contrast takes precedence.
    unsafe {
        let menu = CreatePopupMenu();
        theme::item(menu, "Нет пункта", false, false);
        let text = "Оформление…";
        assert_ne!(AppendMenuW(menu, MF_CHECKED, 1, wide(text).as_ptr()), 0);
        theme::item(menu, text, true, false);
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_DATA | MIIM_FTYPE,
            ..Default::default()
        };
        assert_ne!(GetMenuItemInfoW(menu, 0, 1, &mut info), 0);
        assert_ne!(info.fType & MFT_OWNERDRAW, 0);
        assert_eq!(info.dwItemData, 1);
        let mut size = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: info.dwItemData,
            ..Default::default()
        };
        assert_eq!(
            SendMessageW(
                window,
                WM_MEASUREITEM,
                0,
                (&mut size as *mut MEASUREITEMSTRUCT) as isize
            ),
            1
        );
        assert!(size.itemWidth > 64 && size.itemHeight >= 28);
        let dc = CreateCompatibleDC(null_mut());
        let bitmap = CreateBitmap(
            size.itemWidth as i32,
            size.itemHeight as i32,
            1,
            32,
            std::ptr::null(),
        );
        let old = SelectObject(dc, bitmap);
        let mut item = DRAWITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: info.dwItemData,
            hDC: dc,
            ..Default::default()
        };
        item.rcItem.right = size.itemWidth as i32;
        item.rcItem.bottom = size.itemHeight as i32;
        for (state, color) in [(0, 0x202020), (ODS_SELECTED, 0x3c4b5f)] {
            item.itemState = state;
            assert_eq!(
                SendMessageW(
                    window,
                    WM_DRAWITEM,
                    0,
                    (&item as *const DRAWITEMSTRUCT) as isize
                ),
                1
            );
            assert_eq!(GetPixel(dc, 0, 0), tray::rgb(color));
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        DestroyMenu(menu);
    }
}
